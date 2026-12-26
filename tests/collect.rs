//! Looks at the real computer, without a window. Runs on Windows and in Wine.
#![cfg(all(windows, not(feature = "demo")))]

use std::net::{TcpListener, TcpStream, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use task_manager::connections::Tracker;
use task_manager::model::{FileInfo, Fresh, Protocol, Text};
use task_manager::rates::Rates;
use task_manager::settings::Page;
use task_manager::sys::collector::{Collector, Focus, Update, Want};
use task_manager::sys::procs::{Depth, Extra, Procs};
use task_manager::sys::{actions, cpu, disks, files, net, startup, users};

/// A program that waits until it is ended.
struct Sleeper(Child);

impl Sleeper {
    fn new() -> Self {
        let mut command = Command::new("cmd.exe");
        Self(command.args(["/c", "pause"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap())
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn finds_itself_and_its_child() {
    let child = Sleeper::new();
    let mut procs = Procs::default();
    let (list, disk) = procs.list(Depth::Facts, Extra { objects: true, efficiency: true });
    assert_eq!(list.len(), disk.len());
    let own = list.iter().find(|process| process.id.pid == std::process::id()).unwrap();
    let path = std::env::current_exe().unwrap();
    assert!(own.info.path.as_deref().unwrap().eq_ignore_ascii_case(&path.to_string_lossy()));
    assert_eq!(own.info.platform, Some("x64"));
    assert!(own.set > 0 && own.threads > 0 && own.id.created > 0);
    assert!(own.info.user.is_some());
    let child = list.iter().find(|process| process.id.pid == child.0.id()).unwrap();
    assert_eq!(child.parent, std::process::id());
    assert!(child.name.eq_ignore_ascii_case("cmd.exe"));
    // Wine does not tell the command.
    let wine = task_manager::sys::find("ntdll.dll", "wine_get_version") != 0;
    assert!(wine || child.info.command.as_deref().unwrap().contains("pause"));
}

#[test]
fn work_shows_as_processor_use() {
    let (mut procs, mut rates) = (Procs::default(), Rates::default());
    let mut processors = cpu::Processors::default();
    processors.look();
    let mut look = |processors: &cpu::Processors| {
        let (mut list, disk) = procs.list(Depth::Path, Extra::default());
        rates.update(&mut list, &disk, task_manager::sys::file_time(), processors.count(), None);
        list.into_iter().find(|process| process.id.pid == std::process::id()).unwrap()
    };
    assert_eq!(look(&processors).cpu, None);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        std::hint::black_box(start.elapsed());
    }
    let share = look(&processors).cpu.unwrap() * processors.count() as f32;
    assert!((40.0..=900.0).contains(&share), "{share}% of one processor");
    let total = processors.look().total.unwrap();
    assert!(total.all > 0.0 && total.all <= 100.0 && total.kernel <= total.all);
}

#[test]
fn ends_processes_and_changes_them() {
    let mut child = Sleeper::new();
    let pid = child.0.id();
    let (list, _) = Procs::default().list(Depth::Path, Extra::default());
    let id = list.iter().find(|process| process.id.pid == pid).unwrap().id;

    actions::set_priority(pid, 4).unwrap();
    assert_eq!(actions::priority(pid), Some(4));
    let (_, all) = actions::affinity(pid).unwrap();
    actions::set_affinity(pid, 1).unwrap();
    assert_eq!(actions::affinity(pid).unwrap(), (1, all));
    assert_ne!(actions::is_critical(pid), Some(true));

    // Another process that had this number before is not this one.
    actions::end(pid, id.created + 1).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(child.0.try_wait().unwrap().is_none());
    actions::end(pid, id.created).unwrap();
    child.0.wait().unwrap();
    actions::end(pid, id.created).unwrap();
}

#[test]
fn writes_a_dump_file() {
    let child = Sleeper::new();
    let path = actions::dump(child.0.id(), "task manager test.exe").unwrap();
    let start = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(&start[..4], b"MDMP");
}

#[test]
fn lists_connections_of_all_four_kinds() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _accepted = server.accept().unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let udp_port = udp.local_addr().unwrap().port();
    let six = TcpListener::bind("[::1]:0").ok();
    let pid = std::process::id();

    let mut tables = net::Tables::default();
    let list = tables.read();
    let find = |protocol, port| list.iter().find(|(ends, _)| ends.protocol == protocol && ends.local_port == port);
    let (ends, state) = find(Protocol::Tcp, port).unwrap();
    assert_eq!((*state, ends.remote, ends.pid), (2, None, pid));
    let (ends, state) = find(Protocol::Tcp, client.local_addr().unwrap().port()).unwrap();
    assert_eq!((*state, ends.remote), (5, Some(("127.0.0.1".parse().unwrap(), port))));
    assert_eq!(find(Protocol::Udp, udp_port).unwrap().0.pid, pid);
    if let Some(six) = six {
        let ends = find(Protocol::Tcp, six.local_addr().unwrap().port()).unwrap().0;
        assert!(ends.local.is_ipv6());
    }

    let mut tracker = Tracker::default();
    tracker.update(0, &list, None);
    drop(udp);
    let after = tracker.update(1000, &tables.read(), None);
    let gone = after.iter().find(|c| c.ends.protocol == Protocol::Udp && c.ends.local_port == udp_port).unwrap();
    assert_eq!(gone.fresh, Fresh::Closed);
}

#[test]
fn reads_names_and_icons() {
    let (send, receive) = channel();
    let mut loader = files::Loader::new(16, move |file, info| drop(send.send((file, info))));
    let program = format!(r"{}\system32\notepad.exe", task_manager::sys::windows_folder());
    loader.want(&program.as_str().into());
    loader.want(&program.as_str().into());
    let library = format!(r"{}\system32\kernel32.dll", task_manager::sys::windows_folder());
    loader.want(&library.as_str().into());
    loader.want(&r"C:\nothing\here.exe".into());
    let mut found = Vec::new();
    for _ in 0..3 {
        found.push(receive.recv_timeout(Duration::from_secs(10)).unwrap());
    }
    assert!(receive.recv_timeout(Duration::from_millis(100)).is_err());
    let named = |(file, info): &(Text, FileInfo)| **file == *library && info.description.is_some();
    assert!(found.iter().any(named));
    let (_, notepad) = found.iter().find(|(file, _)| **file == *program).unwrap();
    let icon = notepad.icon.as_ref().unwrap();
    assert_eq!((icon.width, icon.pixels.len()), (16, 16 * 16 * 4));
}

#[test]
fn asks_about_the_computer() {
    let facts = cpu::facts();
    assert!(facts.logical > 0 && facts.cores > 0 && facts.nodes.len() == facts.logical as usize, "{facts:?}");
    let memory = cpu::memory();
    assert!(memory.total > 0 && memory.used() <= memory.total, "{memory:?}");
    let mut processors = cpu::Processors::default().look();
    let all = cpu::count(&mut processors);
    assert!(all.total == memory.total && all.committed > 0 && processors.processes > 0, "{all:?}");
    let _ = cpu::memory_facts();
    // These may be empty in Wine, but have to come back.
    let _ = disks::Disks::default().look(0, false, true);
    let _ = net::Adapters::default().look(0, false, true, true);
    let _ = users::sessions();
    let _ = startup::list();
}

#[test]
fn the_collector_answers_and_pauses() {
    let (send, receive) = channel();
    let send = std::sync::Mutex::new(send);
    let interval = Some(Duration::from_millis(500));
    let mut want = Want { page: Page::Network, visible: true, interval, focus: Focus::Cpu, ..Default::default() };
    let collector = Collector::start(want, 16, move || drop(send.lock().unwrap().send(())));
    let wait = |what: &dyn Fn(&Update) -> bool| {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            let _ = receive.recv_timeout(Duration::from_millis(100));
            if collector.take().iter().any(what) {
                return;
            }
        }
        panic!("no answer");
    };
    wait(&|update| matches!(update, Update::Connections(_)));
    want.page = Page::Performance;
    collector.want(want);
    wait(&|update| matches!(update, Update::Facts(_)));
    wait(&|update| matches!(update, Update::Totals(totals) if totals.cpu.total.is_some()));
    want.page = Page::Services;
    collector.want(want);
    wait(&|update| matches!(update, Update::Services(list) if !list.is_empty()));

    // Minimized, it mostly looks at processors and memory only.
    want.visible = false;
    collector.want(want);
    wait(&|update| matches!(update, Update::Totals(totals) if totals.quick && totals.memory.total > 0));
    want.visible = true;

    want.interval = None;
    collector.want(want);
    std::thread::sleep(Duration::from_millis(500));
    collector.take();
    std::thread::sleep(Duration::from_millis(1200));
    assert!(collector.take().is_empty());
    collector.refresh();
    wait(&|update| matches!(update, Update::Services(_)));
    collector.stop();
}

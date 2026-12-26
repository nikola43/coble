//! How current is a container's view of files that change on the Mac?
//! `fresh serve` runs in the container. `fresh <port> <dir>` on the Mac changes a file in the
//! mounted <dir>, asks the container about it at once, and counts the answers that are out of date.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};
use std::{fs, thread};

fn serve() {
    for stream in TcpListener::bind("0.0.0.0:7000").unwrap().incoming() {
        let mut stream = stream.unwrap();
        stream.set_nodelay(true).unwrap();
        for line in BufReader::new(stream.try_clone().unwrap()).lines() {
            let Ok(line) = line else { break };
            let (op, name) = line.split_once(' ').unwrap();
            let path = format!("/w/{name}");
            let answer = match op {
                "stat" => fs::metadata(path).map_or("none".into(), |m| m.len().to_string()),
                _ => fs::read_to_string(path).unwrap_or("none".into()),
            };
            stream.write_all(format!("{answer}\n").as_bytes()).unwrap();
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "serve" {
        return serve();
    }
    let mut stream = (0..50)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(100));
            let mut s = TcpStream::connect(format!("127.0.0.1:{}", args[1])).ok()?;
            s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
            s.write_all(b"stat x\n").ok()?;
            (s.read(&mut [0; 16]).ok()? > 0).then_some(s)
        })
        .expect("the container does not answer");
    stream.set_nodelay(true).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut ask = |op: &str, name: &str| {
        stream.write_all(format!("{op} {name}\n").as_bytes()).unwrap();
        let mut answer = String::new();
        reader.read_line(&mut answer).unwrap();
        answer.trim_end().to_string()
    };
    let path = |name: &str| format!("{}/{name}", args[2]);
    let cases = [
        "created", "rewritten", "same size", "replaced", "deleted", "kept open", "stat created", "stat rewritten",
    ];
    let mut late = false;
    for case in cases {
        let (mut stale, mut longest) = (0, Duration::ZERO);
        let rounds = 40;
        for i in 0..rounds {
            let name = format!("{}{i}", case.replace(' ', "-"));
            let op = if case.starts_with("stat") { "stat" } else { "read" };
            let new = if case == "same size" { "NEW".into() } else { format!("new content {i}") };
            if !case.ends_with("created") {
                fs::write(path(&name), "old").unwrap();
                thread::sleep(Duration::from_millis(30)); // let the news of this one pass
            }
            for _ in 0..3 {
                ask(op, &name);
            }
            let mut open = None;
            match case {
                "replaced" => {
                    fs::write(path("tmp"), &new).unwrap();
                    fs::rename(path("tmp"), path(&name)).unwrap();
                }
                "deleted" => fs::remove_file(path(&name)).unwrap(),
                "kept open" => {
                    let mut f = fs::File::create(path(&name)).unwrap();
                    f.write_all(new.as_bytes()).unwrap();
                    open = Some(f);
                }
                _ => fs::write(path(&name), &new).unwrap(),
            }
            let want = match (op, case) {
                (_, "deleted") => "none".into(),
                ("stat", _) => new.len().to_string(),
                _ => new,
            };
            let changed = Instant::now();
            let mut asked = 1;
            while ask(op, &name) != want {
                asked += 1;
                assert!(changed.elapsed() < Duration::from_secs(5), "{case}: never saw the change");
            }
            if asked > 1 {
                stale += 1;
                longest = longest.max(changed.elapsed());
            }
            drop(open);
        }
        println!("{case:<15} out of date {stale:>2} of {rounds}, for up to {:.1} ms", longest.as_secs_f64() * 1e3);
        late |= stale > 0 && !case.starts_with("stat");
    }
    std::process::exit(late as i32);
}

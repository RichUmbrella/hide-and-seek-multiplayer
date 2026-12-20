//! Manual check: `lobby host NAME`, or `lobby join CODE NAME`. Sends a ping each second.
use hns_net::{Event, Session};
use std::{env, thread::sleep, time::{Duration, Instant}};
fn main() {
    let a: Vec<String> = env::args().collect();
    let s = if a[1] == "host" { Session::host(&a[2]) } else { Session::join(&a[2], &a[3]).unwrap() };
    let (t, mut last) = (Instant::now(), Instant::now());
    loop {
        while let Some(e) = s.poll() {
            match &e {
                Event::Data { from, bytes } => println!("{:>6.2} from {from}: {}", t.elapsed().as_secs_f32(), String::from_utf8_lossy(bytes)),
                e => println!("{:>6.2} {e:?}", t.elapsed().as_secs_f32()),
            }
            if matches!(e, Event::Closed(_)) { return }
        }
        if last.elapsed() > Duration::from_secs(1) {
            last = Instant::now();
            s.send(b"reliable".to_vec());
            s.send_fast(b"fast".to_vec());
        }
        sleep(Duration::from_millis(10));
    }
}

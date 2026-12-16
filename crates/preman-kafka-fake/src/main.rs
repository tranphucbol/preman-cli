//! `preman-kafka-fake [port] [topic:partitions ...]`: the fake broker on its own, to try the CLI
//! against by hand. It serves until it is stopped.

use preman_kafka_fake::{FakeBroker, FakeBrokerOptions};

const DEFAULT_PORT: u16 = 9092;
const DEFAULT_TOPIC: (&str, i32) = ("orders", 3);

fn main() -> std::io::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let port = arguments
        .next()
        .and_then(|port| port.parse().ok())
        .unwrap_or(DEFAULT_PORT);
    let mut topics: Vec<(String, i32)> = arguments
        .filter_map(|topic| {
            let (name, count) = topic.split_once(':')?;
            Some((name.to_owned(), count.parse().ok()?))
        })
        .collect();
    if topics.is_empty() {
        topics.push((DEFAULT_TOPIC.0.to_owned(), DEFAULT_TOPIC.1));
    }
    let broker = FakeBroker::start(FakeBrokerOptions {
        topics: topics.clone(),
        port,
        ..FakeBrokerOptions::default()
    })?;
    println!("fake Kafka broker on {} with {topics:?}", broker.address());
    loop {
        std::thread::park();
    }
}

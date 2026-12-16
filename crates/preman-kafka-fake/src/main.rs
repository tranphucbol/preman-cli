//! `preman-kafka-fake [port] [topic:partitions ...] [subject=schema.avsc ...]`: the fake broker
//! on its own, to try the CLI against by hand. A `subject=file` argument also starts a fake schema
//! registry on the next port, serving that Avro schema under that subject. It serves until it is
//! stopped.

use preman_kafka_fake::{FakeBroker, FakeBrokerOptions, FakeRegistry};

const DEFAULT_PORT: u16 = 9092;
const DEFAULT_TOPIC: (&str, i32) = ("orders", 3);
const FIRST_SCHEMA_ID: u32 = 1;

fn main() -> std::io::Result<()> {
    let mut arguments = std::env::args().skip(1).peekable();
    let port = match arguments.peek().and_then(|port| port.parse().ok()) {
        Some(port) => {
            arguments.next();
            port
        }
        None => DEFAULT_PORT,
    };
    let mut topics: Vec<(String, i32)> = Vec::new();
    let mut schemas: Vec<(String, u32, String)> = Vec::new();
    for argument in arguments {
        if let Some((subject, file)) = argument.split_once('=') {
            let id = FIRST_SCHEMA_ID + u32::try_from(schemas.len()).unwrap_or(u32::MAX);
            schemas.push((subject.to_owned(), id, std::fs::read_to_string(file)?));
        } else if let Some((name, count)) = argument.split_once(':')
            && let Ok(count) = count.parse()
        {
            topics.push((name.to_owned(), count));
        }
    }
    if topics.is_empty() {
        topics.push((DEFAULT_TOPIC.0.to_owned(), DEFAULT_TOPIC.1));
    }
    let broker = FakeBroker::start(FakeBrokerOptions {
        topics: topics.clone(),
        port,
        ..FakeBrokerOptions::default()
    })?;
    println!("fake Kafka broker on {} with {topics:?}", broker.address());
    let _registry = if schemas.is_empty() {
        None
    } else {
        let subjects: Vec<String> = schemas
            .iter()
            .map(|(subject, ..)| subject.clone())
            .collect();
        let registry = FakeRegistry::start_on(port.saturating_add(1), schemas)?;
        println!(
            "fake schema registry on {} with {subjects:?}",
            registry.url()
        );
        Some(registry)
    };
    loop {
        std::thread::park();
    }
}

//! The cluster's topics and their partition counts, listed once for a whole run.

use std::collections::BTreeMap;

use preman_errors::{Exit, PremanError};
use rskafka::client::Client;

/// Partition counts by topic name. Listed on first use and again only when a topic or a
/// partition is missing from the list, so a run of many records asks the cluster once.
#[derive(Debug, Default)]
pub struct Topics {
    listed: Option<BTreeMap<String, i32>>,
}

impl Topics {
    /// How many partitions `topic` has; an error when the cluster does not have it.
    pub async fn partitions(&mut self, client: &Client, topic: &str) -> Result<i32, PremanError> {
        if let Some(count) = self.known(topic) {
            return Ok(count);
        }
        self.listed = Some(list(client, topic).await?);
        self.known(topic).ok_or_else(|| missing(topic))
    }

    /// How many partitions `topic` has, listed again once when `partition` is past what was
    /// listed: partitions are added to a live topic, and a run outlives the listing.
    pub async fn partitions_covering(
        &mut self,
        client: &Client,
        topic: &str,
        partition: i32,
    ) -> Result<i32, PremanError> {
        let count = self.partitions(client, topic).await?;
        if partition < count {
            return Ok(count);
        }
        self.listed = Some(list(client, topic).await?);
        self.known(topic).ok_or_else(|| missing(topic))
    }

    fn known(&self, topic: &str) -> Option<i32> {
        self.listed
            .as_ref()
            .and_then(|listed| listed.get(topic).copied())
            .filter(|count| *count > 0)
    }
}

async fn list(client: &Client, topic: &str) -> Result<BTreeMap<String, i32>, PremanError> {
    let topics = client.list_topics().await.map_err(|error| {
        PremanError::new(format!(
            "the Kafka broker did not list its topics while looking for \"{topic}\""
        ))
        .with_details([error.to_string()])
        .with_exit_code(Exit::Transport)
    })?;
    Ok(topics
        .into_iter()
        .map(|found| {
            let count = i32::try_from(found.partitions.len()).unwrap_or(i32::MAX);
            (found.name, count)
        })
        .collect())
}

/// Every topic the cluster lists, by name, with its partition count: what a topic picker offers.
pub async fn list_all(client: &Client) -> Result<Vec<(String, i32)>, PremanError> {
    let topics = client.list_topics().await.map_err(|error| {
        PremanError::new("the Kafka broker did not list its topics")
            .with_details([error.to_string()])
            .with_exit_code(Exit::Transport)
    })?;
    let listed: BTreeMap<String, i32> = topics
        .into_iter()
        .map(|found| {
            let count = i32::try_from(found.partitions.len()).unwrap_or(i32::MAX);
            (found.name, count)
        })
        .collect();
    Ok(listed.into_iter().collect())
}

pub(crate) fn missing(topic: &str) -> PremanError {
    PremanError::new(format!(
        "topic \"{topic}\" does not exist on the Kafka cluster"
    ))
    .with_exit_code(Exit::Transport)
}

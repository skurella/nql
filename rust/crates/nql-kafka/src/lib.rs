//! Kafka topics: sources that are read and followed, and places results go.
//!
//! A location is `kafka://BROKER[,BROKER]/TOPIC`. A topic read as `json` or
//! `text` is a list of its records' values in the order partition, offset; read
//! as `debezium` it is the table the change events give. Positions are the next
//! offset of each partition: no consumer group is joined.

mod changes;
mod client;
mod connect;
mod debezium;
mod decode;
mod feed;
mod identity;
mod progress;
mod read;
mod replica;
mod tail;
mod upsert;
mod write;

use nql::package::prelude::*;
use nql::package::Result;
use serde::Deserialize;
use serde_json::Value as Json;

use client::Cluster;
use decode::Format;

pub fn package() -> Kafka {
    Kafka
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Kafka;

/// The options that say which topic.
#[derive(Deserialize, Default)]
pub(crate) struct Place {
    location: Option<String>,
    brokers: Option<String>,
    topic: Option<String>,
    /// Checked by hand: what `serde` says of a value that does not fit
    /// repeats it, and a password may be in it.
    #[serde(default)]
    config: Json,
}

#[derive(Deserialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum From {
    #[default]
    Beginning,
    Latest,
}

/// One field or several: `id`, `"a,b"` or `[a, b]`.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Fields {
    One(String),
    Many(Vec<String>),
}

impl Fields {
    pub fn names(self) -> Vec<String> {
        match self {
            Fields::One(text) => text.split(',').map(|f| f.trim().to_string()).collect(),
            Fields::Many(names) => names,
        }
    }
}

impl Place {
    /// The cluster and the topic, from a location or from `brokers` and `topic`.
    fn resolve(self) -> Result<(Cluster, String)> {
        let fail = |message: &str| PackageError::new(format!("options: {message}"));
        let (mut brokers, mut topic) = (self.brokers, self.topic);
        // A user and a password would be repeated by every message.
        let has_user = |text: &Option<String>| text.as_ref().is_some_and(|t| t.contains('@'));
        let location = has_user(&self.location);
        if location || has_user(&brokers) {
            return Err(fail(
                "brokers take no user or password: give them in 'config', as sasl.username and \
                 sasl.password",
            ));
        }
        if let Some(location) = &self.location {
            let rest = location.strip_prefix("kafka://").unwrap_or(location);
            let (hosts, name) = rest.split_once('/').unwrap_or((rest, ""));
            if brokers.is_some() && !hosts.is_empty() {
                return Err(fail("both 'location' and 'brokers' given"));
            }
            if topic.is_some() && !name.is_empty() {
                return Err(fail("both 'location' and 'topic' given"));
            }
            brokers = brokers.or((!hosts.is_empty()).then(|| hosts.to_string()));
            topic = topic.or((!name.is_empty()).then(|| name.to_string()));
        }
        let brokers = brokers.ok_or_else(|| fail("no 'brokers'"))?;
        let topic = topic.ok_or_else(|| fail("no 'topic'"))?;
        let legal = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        if !topic.chars().all(legal) {
            return Err(fail(&format!("'{topic}' is no topic's name")));
        }
        let config = match self.config {
            Json::Null => Default::default(),
            Json::Object(config) => config,
            _ => return Err(fail("'config' is a map of client options by name")),
        };
        let config = config.into_iter().map(|(name, value)| {
            let text = match value {
                Json::String(text) => text,
                other => other.to_string(),
            };
            (name, text)
        });
        Ok((Cluster::new(brokers, config.collect()), topic))
    }
}

impl Package for Kafka {
    fn manifest(&self) -> Manifest {
        Manifest::new("kafka", "Kafka topics")
            .schemes(&["kafka"])
            .option(
                "location",
                "kafka://broker[,broker]/topic, in place of the next two",
            )
            .option("brokers", "host:port, several with commas")
            .option("topic", "the topic")
            .option(
                "config",
                "more client options by name, as security.protocol",
            )
            .option(
                "format",
                "json (default), text, debezium or changes (a stream of one value)",
            )
            .option(
                "type",
                "reading: the type of each value, written in NQL; else dynamic",
            )
            .option("from", "reading: beginning (default) or latest")
            .option(
                "record",
                "reading: true makes rows of key, value, partition, offset, time, headers",
            )
            .option(
                "key_type",
                "reading with record: the key's type, as JSON; else text",
            )
            .option(
                "key",
                "the fields that make a record's key; reading debezium, that name a row",
            )
            .option("name", "keeping: what names the replica; default nq.TOPIC")
            .option("partitions", "writing: of a topic that is made; default 1")
            .writes()
    }

    fn open(&self, options: Options, context: &Context) -> Result<Source> {
        read::open(options.parse()?, context)
    }

    fn create(&self, options: Options) -> Result<Box<dyn Writer>> {
        Ok(Box::new(write::TopicWriter::new(options.parse()?)?))
    }

    fn keep(&self, options: Options) -> Result<Box<dyn Replica>> {
        Ok(Box::new(replica::TopicReplica::new(options.parse()?)?))
    }
}

/// The format written, `json` where none is.
pub(crate) fn written(format: Option<Format>) -> Result<Format> {
    match format.unwrap_or(Format::Json) {
        Format::Text => Err(PackageError::new("options: 'text' is only read")),
        format => Ok(format),
    }
}

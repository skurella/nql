//! A database, topics and two directories of one run's own, and the two
//! processes.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::Duration;

use postgres::{Client, NoTls};
use rdkafka::admin::{AdminClient, AdminOptions, NewTopic, TopicReplication};
use rdkafka::client::DefaultClientContext;
use rdkafka::error::KafkaError;
use rdkafka::ClientConfig;

pub const NQ: &str = env!("CARGO_BIN_EXE_nq");

#[derive(Clone, Copy)]
pub enum Which {
    Here,
    There,
}

pub struct Demo {
    server: String,
    database: String,
    pub url: String,
    pub broker: String,
    pub clicks: String,
    pub changes: String,
    pub here: PathBuf,
    pub there: PathBuf,
    /// What the two configs read from the environment.
    environment: Vec<(&'static str, String)>,
}

impl Demo {
    pub fn new(server: &str, broker: &str) -> Demo {
        let name = format!("nq_live_{}", std::process::id());
        let mut client = Client::connect(server, NoTls).expect("the server");
        client
            .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
            .expect("no database");
        client
            .batch_execute(&format!("CREATE DATABASE {name} TEMPLATE template0"))
            .expect("a database");
        let (base, _) = server.rsplit_once('/').expect("a url with a database");
        let url = format!("{base}/{name}");

        // The example's files, in directories of this run.
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/streaming/live");
        let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("live");
        let _ = fs::remove_dir_all(&base);
        let [here, there] = ["here", "there"].map(|side| {
            let directory = base.join(side);
            fs::create_dir_all(&directory).expect("a directory");
            fs::copy(
                example.join(side).join("nq.yaml"),
                directory.join("nq.yaml"),
            )
            .expect("nq.yaml");
            directory
        });
        let schema = fs::read_to_string(example.join("schema.sql")).expect("schema.sql");
        let mut client = Client::connect(&url, NoTls).expect("the database");
        client.batch_execute(&schema).expect("the schema");

        let clicks = format!("{name}_clicks");
        let changes = format!("{name}_changes");
        three_partitions(broker, &clicks);
        let environment = vec![
            ("SHOP", url.clone()),
            ("SLOT", name.clone()),
            ("KAFKA", broker.to_string()),
            ("CLICKS", clicks.clone()),
            ("CHANGES", changes.clone()),
            ("NAME", name.clone()),
        ];
        Demo {
            server: server.to_string(),
            database: name,
            url,
            broker: broker.to_string(),
            clicks,
            changes,
            here,
            there,
            environment,
        }
    }

    pub fn nq(&self, directory: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(NQ);
        command
            .args(args)
            .current_dir(directory)
            .stdin(Stdio::null());
        command.envs(self.environment.iter().map(|(n, v)| (n, v)));
        command
    }

    /// What an `nq` that ends by itself prints.
    pub fn output(&self, directory: &Path, args: &[&str]) -> String {
        let output = self.nq(directory, args).output().expect("nq runs");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {said}");
        String::from_utf8(output.stdout).expect("text")
    }

    pub fn start(&self, which: Which) -> Process {
        let (directory, views) = match which {
            Which::Here => (&self.here, 1),
            Which::There => (&self.there, 3),
        };
        let mut child = self
            .nq(directory, &["run"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("nq starts");
        let stderr = child.stderr.take().expect("piped");
        let (send, said) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = send.send(line);
            }
        });
        Process {
            which,
            child,
            said,
            views,
        }
    }
}

impl Drop for Demo {
    fn drop(&mut self) {
        if let Ok(admin) = admin(&self.broker) {
            let topics = [self.clicks.as_str(), self.changes.as_str()];
            let gone = admin.delete_topics(&topics, &AdminOptions::new());
            let _ = futures_executor::block_on(gone);
        }
        if let Ok(mut client) = Client::connect(&self.url, NoTls) {
            let slots = format!(
                "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
                 WHERE database = '{}'",
                self.database
            );
            for _ in 0..50 {
                if client.batch_execute(&slots).is_ok() {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        if let Ok(mut client) = Client::connect(&self.server, NoTls) {
            let sql = format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.database);
            let _ = client.batch_execute(&sql);
        }
    }
}

fn admin(broker: &str) -> Result<AdminClient<DefaultClientContext>, KafkaError> {
    ClientConfig::new()
        .set("bootstrap.servers", broker)
        .create()
}

fn three_partitions(broker: &str, topic: &str) {
    let admin = admin(broker).expect("an admin client");
    let new = NewTopic::new(topic, 3, TopicReplication::Fixed(1));
    let options = AdminOptions::new().operation_timeout(Some(Duration::from_secs(10)));
    let made = futures_executor::block_on(admin.create_topics([&new], &options));
    made.expect("the topic");
}

/// A running `nq run`, killed when dropped.
pub struct Process {
    pub which: Which,
    child: Child,
    said: Receiver<String>,
    views: usize,
}

impl Process {
    /// Waits until every view has said it is up to date.
    pub fn up_to_date(&mut self) {
        let mut heard = Vec::new();
        while heard.len() < self.views {
            match self.said.recv_timeout(Duration::from_secs(30)) {
                Ok(line) if line.ends_with("up to date") => heard.push(line),
                Ok(line) => panic!("nq said: {line}"),
                Err(error) => panic!("after {heard:?}: {error}"),
            }
        }
    }

    pub fn still_running(&mut self) {
        let ended = self.child.try_wait().expect("a child");
        let said: Vec<String> = self.said.try_iter().collect();
        assert!(ended.is_none(), "nq ended on its own: {said:?}");
    }

    /// SIGKILL, to a process that has not ended by itself.
    pub fn kill(&mut self) {
        self.still_running();
        self.child.kill().expect("killed");
        self.child.wait().expect("ended");
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use gridflow_api::fx::install_crypto_provider;

pub fn command(workdir: &Path, env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gridflow-api"));
    for (name, _) in std::env::vars() {
        if name.starts_with("GRIDFLOW_") || name == "RUST_LOG" {
            command.env_remove(name);
        }
    }
    command
        .current_dir(workdir)
        .env("GRIDFLOW_BIND", "127.0.0.1:0")
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

pub struct Server {
    pub child: Child,
    pub log: String,
    pub address: String,
    stdout: BufReader<ChildStdout>,
}

impl Server {
    pub fn start(workdir: &Path, env: &[(&str, &str)]) -> Server {
        install_crypto_provider();
        let mut child = command(workdir, env).spawn().unwrap();
        let mut server = Server {
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            log: String::new(),
            address: String::new(),
        };
        server.read_until("GridFlow API listening");
        let port = server.log.rsplit("127.0.0.1:").next().unwrap();
        let port: String = port.chars().take_while(char::is_ascii_digit).collect();
        server.address = format!("127.0.0.1:{port}");
        server
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    pub fn read_line(&mut self) {
        assert_ne!(self.stdout.read_line(&mut self.log).unwrap(), 0);
    }

    pub fn read_until(&mut self, text: &str) {
        while !self.log.contains(text) {
            self.read_line();
        }
    }

    pub fn stop(mut self) -> String {
        self.child.kill().unwrap();
        self.stdout.read_to_string(&mut self.log).unwrap();
        let mut errors = self.child.stderr.take().unwrap();
        errors.read_to_string(&mut self.log).unwrap();
        std::mem::take(&mut self.log)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

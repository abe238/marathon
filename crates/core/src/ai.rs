//! AI-aware mode: keep the Mac awake while AI agents and local models are
//! working, and let it sleep again once they go quiet.
//!
//! It watches activity, not mere presence: a coding agent left open in a
//! terminal, or a model server with nothing to do, does not keep the Mac
//! up. Pure logic over process samples, so it all tests without a Mac.

use std::collections::HashMap;
use std::time::Duration;

/// What kind of AI tool a process is. They differ in how busy "working"
/// looks: an agent mostly waits on the network and uses little CPU, while
/// a model server works hard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A coding agent: Claude Code, Codex and the like.
    Agent,
    /// A local model runner: Ollama, llama.cpp, MLX, LM Studio and the like.
    Server,
    /// A desktop app that runs agents (the Claude app, ChatGPT, Cursor).
    /// Its own drawing uses some CPU, so it needs more to count as working.
    App,
}

/// A known AI tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tool {
    /// The name shown to the user.
    pub label: &'static str,
    pub kind: Kind,
    /// Process or script names that identify it: lowercase, any case
    /// matches; an app's name must match exactly, so the Claude app is not
    /// taken for the `claude` command. A name also matches as the start of
    /// a dotted name ("mlx_lm" matches "mlx_lm.server").
    pub names: &'static [&'static str],
}

use Kind::{Agent, App, Server};

/// Every tool AI-aware mode knows. Add a line here to support another.
#[rustfmt::skip]
pub const TOOLS: &[Tool] = &[
    // Coding agents, by command name.
    Tool { label: "Claude Code", kind: Agent, names: &["claude"] },
    Tool { label: "Codex", kind: Agent, names: &["codex"] },
    Tool { label: "Cursor Agent", kind: Agent, names: &["cursor-agent"] },
    Tool { label: "Gemini CLI", kind: Agent, names: &["gemini"] },
    Tool { label: "Grok", kind: Agent, names: &["grok"] },
    Tool { label: "opencode", kind: Agent, names: &["opencode"] },
    Tool { label: "pi", kind: Agent, names: &["pi"] },
    Tool { label: "Aider", kind: Agent, names: &["aider"] },
    Tool { label: "Goose", kind: Agent, names: &["goose"] },
    Tool { label: "Amp", kind: Agent, names: &["amp"] },
    Tool { label: "Crush", kind: Agent, names: &["crush"] },
    Tool { label: "Droid", kind: Agent, names: &["droid"] },
    Tool { label: "Copilot CLI", kind: Agent, names: &["copilot"] },
    Tool { label: "Qwen Code", kind: Agent, names: &["qwen"] },
    // Desktop apps that run agents, by their exact app name.
    Tool { label: "the Claude app", kind: App, names: &["Claude"] },
    Tool { label: "ChatGPT", kind: App, names: &["ChatGPT"] },
    Tool { label: "Cursor", kind: App, names: &["Cursor"] },
    Tool { label: "Windsurf", kind: App, names: &["Windsurf"] },
    // Local model runners.
    Tool { label: "Ollama", kind: Server, names: &["ollama"] },
    Tool { label: "llama.cpp", kind: Server, names: &["llama-server", "llama-cli", "llama-run", "llama"] },
    Tool { label: "MLX", kind: Server, names: &["mlx_lm", "mlx-lm", "mlx_vlm", "mlx-serve", "mlx_serve"] },
    Tool { label: "LM Studio", kind: Server, names: &["lm studio", "lms", "lmstudio"] },
    Tool { label: "oMLX", kind: Server, names: &["omlx"] },
    Tool { label: "Nativ", kind: Server, names: &["nativ"] },
    Tool { label: "vLLM", kind: Server, names: &["vllm"] },
    Tool { label: "KoboldCpp", kind: Server, names: &["koboldcpp"] },
    Tool { label: "LocalAI", kind: Server, names: &["local-ai", "localai"] },
    Tool { label: "Jan", kind: Server, names: &["jan"] },
    Tool { label: "Msty", kind: Server, names: &["msty"] },
    Tool { label: "exo", kind: Server, names: &["exo"] },
];

/// Programs that run other programs: for these, the script they run
/// names the tool (`node …/bin/pi`, `python -m mlx_lm.server`).
pub const INTERPRETERS: &[&str] = &[
    "node", "bun", "deno", "python", "python3", "uv", "uvx", "npx", "java",
];

/// The tool a process is, from its name and, for interpreters, the first
/// few arguments.
pub fn identify(name: &str, args: &[String]) -> Option<&'static Tool> {
    if let Some(app) = TOOLS
        .iter()
        .find(|t| t.kind == App && t.names.contains(&name))
    {
        return Some(app);
    }
    let name = name.to_lowercase();
    let interpreter = INTERPRETERS
        .iter()
        .any(|i| name == *i || name.starts_with(&format!("{i}3.")));
    let candidates = std::iter::once(name.clone()).chain(
        args.iter()
            .skip(1)
            .filter(|a| !a.starts_with('-'))
            .take(if interpreter { 2 } else { 0 })
            .map(|a| a.rsplit('/').next().unwrap_or(a).to_lowercase()),
    );
    candidates.into_iter().find_map(|c| {
        TOOLS
            .iter()
            .filter(|t| t.kind != App)
            .find(|t| t.names.iter().any(|n| matches(n, &c)))
    })
}

fn matches(name: &str, candidate: &str) -> bool {
    candidate == name
        || candidate
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// One running AI tool, with the CPU time used so far by it and every
/// process it started (an agent's builds and tests count as its work),
/// except those under another AI tool, which count for that one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub pid: u32,
    pub tool: &'static Tool,
    pub cpu: Duration,
}

/// Average CPU use, as a share of one core, that counts as working.
const AGENT_BUSY: f64 = 0.005;
const SERVER_BUSY: f64 = 0.05;
const APP_BUSY: f64 = 0.05;
/// GPU use that counts as a model running, while a model server is up.
const GPU_BUSY: u8 = 20;

/// How often to look. Each look reads the process table once: well under
/// a millisecond of CPU.
pub const SAMPLE_EVERY: Duration = Duration::from_secs(15);

/// How long to stay awake after the last sign of work, so the gaps while
/// an agent waits on a model's reply don't let the Mac sleep.
pub const GRACE: Duration = Duration::from_secs(5 * 60);

/// Turns a series of samples into "is AI working right now".
#[derive(Debug, Default)]
pub struct Watch {
    /// CPU time per pid at the last sample, and when that was.
    last: HashMap<u32, Duration>,
    last_at: Option<Duration>,
    /// When work was last seen, and by which tool.
    busy: Option<(Duration, &'static str)>,
}

impl Watch {
    /// Takes a sample: the AI tools running at `now` (a monotonic clock)
    /// and the GPU use in percent, if known. Returns why to stay awake.
    pub fn sample(&mut self, now: Duration, seen: &[Seen], gpu: Option<u8>) -> Option<String> {
        let elapsed = self.last_at.map(|t| now.saturating_sub(t));
        // When several work at once, name an agent before a model runner
        // before an app: the most specific answer to "what is working".
        let working = seen
            .iter()
            .filter(|s| {
                let Some(elapsed) = elapsed.filter(|e| !e.is_zero()) else {
                    return false;
                };
                let before = self.last.get(&s.pid).copied().unwrap_or(s.cpu);
                let share = s.cpu.saturating_sub(before).as_secs_f64() / elapsed.as_secs_f64();
                share
                    >= match s.tool.kind {
                        Agent => AGENT_BUSY,
                        Server => SERVER_BUSY,
                        App => APP_BUSY,
                    }
            })
            .min_by_key(|s| s.tool.kind as u8);
        let gpu_server = seen
            .iter()
            .find(|s| s.tool.kind == Server)
            .filter(|_| gpu.is_some_and(|g| g >= GPU_BUSY));
        if let Some(s) = working.or(gpu_server) {
            self.busy = Some((now, s.tool.label));
        }
        self.last = seen.iter().map(|s| (s.pid, s.cpu)).collect();
        self.last_at = Some(now);
        self.reason(now)
    }

    /// Whether no sample has been taken yet; the first only sets a
    /// baseline, so the next can come sooner.
    pub fn is_new(&self) -> bool {
        self.last_at.is_none()
    }

    /// Why to stay awake at `now`, if AI worked within the grace period.
    pub fn reason(&self, now: Duration) -> Option<String> {
        let (at, label) = self.busy?;
        (now.saturating_sub(at) < GRACE).then(|| format!("{label} is working"))
    }

    /// When the current reason runs out if nothing new happens.
    pub fn expires(&self) -> Option<Duration> {
        self.busy.map(|(at, _)| at + GRACE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn identifies_tools_by_name_or_script() {
        let label = |n: &str, a: &[&str]| identify(n, &args(a)).map(|t| t.label);
        assert_eq!(label("claude", &[]), Some("Claude Code"));
        assert_eq!(label("ollama", &["ollama", "serve"]), Some("Ollama"));
        assert_eq!(label("llama-server", &[]), Some("llama.cpp"));
        assert_eq!(label("LM Studio", &[]), Some("LM Studio"));
        assert_eq!(label("node", &["node", "/opt/homebrew/bin/pi"]), Some("pi"));
        assert_eq!(
            label(
                "Python",
                &["python3", "-m", "mlx_lm.server", "--port", "8080"]
            ),
            Some("MLX")
        );
        assert_eq!(
            label("python3.12", &["python3.12", "-m", "vllm"]),
            Some("vLLM")
        );
        // A non-interpreter's arguments don't count, nor do unknown names.
        assert_eq!(label("vim", &["vim", "claude"]), None);
        assert_eq!(label("node", &["node", "server.js"]), None);
        assert_eq!(label("claudette", &[]), None);
        // The Claude app is not the `claude` command.
        assert_eq!(label("Claude", &[]), Some("the Claude app"));
        assert_eq!(label("CLAUDE", &[]), Some("Claude Code"));
    }

    fn tool(label: &str) -> &'static Tool {
        TOOLS.iter().find(|t| t.label == label).unwrap()
    }

    fn seen(pid: u32, label: &str, cpu_ms: u64) -> Seen {
        Seen {
            pid,
            tool: tool(label),
            cpu: Duration::from_millis(cpu_ms),
        }
    }

    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn busy_agent_holds_and_grace_runs_out() {
        let mut w = Watch::default();
        // First sample only sets the baseline.
        assert_eq!(w.sample(S(0), &[seen(7, "Claude Code", 1000)], None), None);
        // 300 ms of CPU in 15 s is 2%: working.
        assert_eq!(
            w.sample(S(15), &[seen(7, "Claude Code", 1300)], None)
                .as_deref(),
            Some("Claude Code is working")
        );
        // Idle afterwards: still held during the grace period...
        assert!(
            w.sample(S(30), &[seen(7, "Claude Code", 1300)], None)
                .is_some()
        );
        assert!(w.reason(S(15) + GRACE - S(1)).is_some());
        // ...then released.
        assert_eq!(w.reason(S(15) + GRACE), None);
        assert_eq!(w.expires(), Some(S(15) + GRACE));
    }

    #[test]
    fn open_but_idle_tools_do_not_hold() {
        let mut w = Watch::default();
        let idle = [seen(7, "Claude Code", 1000), seen(9, "Ollama", 5000)];
        w.sample(S(0), &idle, Some(3));
        // 30 ms in 15 s is 0.2%: an idle terminal, not work.
        let idle = [seen(7, "Claude Code", 1030), seen(9, "Ollama", 5100)];
        assert_eq!(w.sample(S(15), &idle, Some(3)), None);
    }

    #[test]
    fn server_needs_real_work_or_a_busy_gpu() {
        let mut w = Watch::default();
        w.sample(S(0), &[seen(9, "Ollama", 0)], None);
        // 400 ms in 15 s (2.7%) is not enough for a server...
        assert_eq!(w.sample(S(15), &[seen(9, "Ollama", 400)], None), None);
        // ...but a busy GPU while it runs is.
        assert_eq!(
            w.sample(S(30), &[seen(9, "Ollama", 400)], Some(85))
                .as_deref(),
            Some("Ollama is working")
        );
        // A busy GPU with no model server (a game, a video) is not AI.
        let mut w = Watch::default();
        w.sample(S(0), &[seen(7, "Claude Code", 0)], Some(90));
        assert_eq!(
            w.sample(S(15), &[seen(7, "Claude Code", 0)], Some(90)),
            None
        );
    }

    #[test]
    fn names_the_agent_when_its_app_is_busy_too() {
        let mut w = Watch::default();
        w.sample(
            S(0),
            &[seen(1, "the Claude app", 0), seen(2, "Claude Code", 0)],
            None,
        );
        let busy = [seen(1, "the Claude app", 5000), seen(2, "Claude Code", 500)];
        assert_eq!(
            w.sample(S(15), &busy, None).as_deref(),
            Some("Claude Code is working")
        );
    }

    #[test]
    fn new_process_starts_from_its_first_sample() {
        let mut w = Watch::default();
        w.sample(S(0), &[], None);
        // Appeared with 10 s of CPU already used: no history, no verdict yet.
        assert_eq!(w.sample(S(15), &[seen(3, "Codex", 10_000)], None), None);
        assert!(w.sample(S(30), &[seen(3, "Codex", 10_500)], None).is_some());
    }
}

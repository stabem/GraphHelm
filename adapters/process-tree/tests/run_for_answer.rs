//! `run_for_answer` on real processes: what macOS may answer without a subtree sweep, and what
//! stays an error there.
#![cfg(unix)]

use graphhelm_process_tree::{BoundedOutput, run_for_answer};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Long enough for a loaded machine; no passing case waits for it.
const PLENTY: Duration = Duration::from_secs(60);

fn shell(script: &str) -> Command {
    let mut command = graphhelm_process::command("sh");
    command
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn answer(script: &str, timeout: Duration) -> Result<Option<BoundedOutput>, String> {
    run_for_answer(shell(script), timeout)
}

#[test]
fn a_command_that_ends_by_itself_gives_its_whole_answer() {
    assert_eq!(
        answer("echo out; echo err >&2", PLENTY),
        Ok(Some((true, "out\n".into(), "err\n".into())))
    );
    assert_eq!(
        answer("echo partial; exit 3", PLENTY),
        Ok(Some((false, "partial\n".into(), String::new())))
    );
}

#[cfg(target_os = "macos")]
mod without_a_sweep {
    use super::{PLENTY, answer, shell};
    use std::time::{Duration, Instant};

    const SHORT: Duration = Duration::from_millis(300);

    fn assert_refused(result: Result<Option<super::BoundedOutput>, String>) {
        let error = result.expect_err("an unswept tree was reported as an answer");
        assert!(error.contains("cleanup inconclusive"), "{error}");
    }

    #[test]
    fn a_passed_deadline_stays_an_error() {
        assert_refused(answer("echo early; sleep 60", SHORT));
    }

    #[test]
    fn an_output_still_held_at_the_deadline_stays_an_error() {
        assert_refused(answer("echo early; sleep 60 & exit 0", SHORT));
    }

    #[test]
    fn a_command_killed_by_a_signal_stays_an_error() {
        assert_refused(answer("echo early; kill -KILL $$", PLENTY));
    }

    #[test]
    fn a_caller_that_needs_the_tree_gone_is_still_refused() {
        assert_refused(graphhelm_process_tree::run_bounded(
            shell("echo out"),
            PLENTY,
        ));
    }

    /// Signal 0 only asks. An orphan is reaped by launchd, so a killed one stops answering.
    fn is_running(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// The process the script left behind, whose id is the script's only output.
    fn left_behind(script: &str) -> i32 {
        let (succeeded, pid, _) = answer(script, PLENTY).unwrap().unwrap();
        assert!(succeeded);
        pid.trim().parse().unwrap()
    }

    #[test]
    fn a_descendant_in_the_group_is_killed() {
        let pid = left_behind("sleep 60 >/dev/null 2>&1 & echo $!");
        let patience = Instant::now() + Duration::from_secs(10);
        while is_running(pid) && Instant::now() < patience {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!is_running(pid), "the group signal did not reach {pid}");
    }

    /// The documented limit: job control (`set -m`) gives the background job its own group. If
    /// this ever goes red because the job is gone, macOS gained a sweep and the docs must say so.
    #[test]
    fn a_descendant_that_left_the_group_survives_as_documented() {
        let pid = left_behind("set -m; sleep 60 >/dev/null 2>&1 & echo $!");
        std::thread::sleep(Duration::from_millis(200));
        let survived = is_running(pid);
        unsafe { libc::kill(pid, libc::SIGKILL) };
        assert!(survived, "{pid} was swept: update the documented limit");
    }
}

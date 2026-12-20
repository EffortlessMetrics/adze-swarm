"""Run one Cargo child in the POSIX controls' own process group."""
import os
import signal
import subprocess


def run_cargo(command, *, cwd, env, stdout, stderr, timeout):
    child = subprocess.Popen(command, cwd=cwd, env=env, stdout=stdout, stderr=stderr,
                             start_new_session=True)
    try:
        return child.wait(timeout=timeout), "exit"
    except BaseException as error:
        # Ctrl-C goes to the driver, not the child's separate session.
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        code = child.wait()
        if isinstance(error, subprocess.TimeoutExpired):
            return code, "timeout"
        raise

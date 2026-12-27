"""Check that a merge group is the reviewed pull request, before relying on it (#1026).

H is the live pull request head, G is the integration commit GitHub built.
The check rebuilds the merge of H into G's parent and requires G's exact tree.
Queue ref suffixes, dates and commit counts are never used as identity.
A match is about content: GitHub does not say which head it built G from, so
a head that changed only its commit messages or history still matches.

This reads GitHub and Git only. It runs no code from the candidate and
changes no pull request, queue entry or setting. It does not verify local
test receipts: `cargo xtask queue-admission validate` does that from the
record, using the live state file written here.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

SHA = re.compile(r"[0-9a-f]{40}")
# The suffix is ignored. Only the number is read, and the tree check confirms it.
QUEUE_REF = re.compile(r"refs/heads/gh-readonly-queue/main/pr-([1-9][0-9]*)-[0-9a-f]{40}")
QUERY = """
query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      number state isDraft headRefOid baseRefName isCrossRepository
      latestOpinionatedReviews(first: 100, writersOnly: true) { pageInfo { hasNextPage } nodes { state } }
      labels(first: 50) { nodes { name } }
      reviewThreads(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes { isResolved }
      }
    }
  }
}
"""
NEXT = {
    "event_invalid": "rerun from a merge_group event for main",
    "group_unsupported": "queue the pull requests as separate entries",
    "live_state_unavailable": "rerun when GitHub can be read",
    "pr_closed": "reopen the pull request or queue an open one",
    "pr_draft": "mark it ready after review, then queue it again",
    "fork_refused": "land the change from a branch in this repository",
    "wrong_base": "retarget the pull request to main",
    "changes_requested": "resolve the requested changes, then queue it again",
    "findings_open": "answer and resolve each review thread, then queue it again",
    "content_mismatch": "remove the entry, review the current head and queue it again",
}


class Refused(Exception):
    def __init__(self, code: str, message: str):
        super().__init__(message)
        self.code = code


def group(event: dict, repository: str) -> dict:
    """Read the group identity from the event GitHub delivered."""
    item = event.get("merge_group") or {}
    name = (event.get("repository") or {}).get("full_name")
    ref = QUEUE_REF.fullmatch(item.get("head_ref") or "")
    head, base = item.get("head_sha") or "", item.get("base_sha") or ""
    if (name != repository or not ref or item.get("base_ref") != "refs/heads/main"
            or not SHA.fullmatch(head) or not SHA.fullmatch(base) or head == base):
        raise Refused("event_invalid", "the event does not identify one merge group for main of this repository")
    return {"number": int(ref[1]), "integration_sha": head, "base_sha": base}


def live_state(repository: str, number: int, query) -> dict:
    """Read every page. A partial answer is no answer."""
    owner, name = repository.split("/")
    open_threads, after, pull = 0, None, None
    try:
        while True:
            page = query(owner, name, number, after)["data"]["repository"]["pullRequest"]
            if pull is not None and page["headRefOid"] != pull["headRefOid"]:
                raise Refused("live_state_unavailable", "the pull request head moved while it was read")
            pull = page
            threads = page["reviewThreads"]
            open_threads += sum(node["isResolved"] is not True for node in threads["nodes"])
            if not threads["pageInfo"]["hasNextPage"]:
                break
            if threads["pageInfo"]["endCursor"] in (None, after):
                raise Refused("live_state_unavailable", "review threads could not be paged")
            after = threads["pageInfo"]["endCursor"]
        if pull["number"] != number or not SHA.fullmatch(pull["headRefOid"]):
            raise Refused("live_state_unavailable", "GitHub answered for another pull request or without a full head SHA")
        reviews = pull["latestOpinionatedReviews"]
        if reviews["pageInfo"]["hasNextPage"]:
            raise Refused("live_state_unavailable", "there are more reviewers than one page holds")
        return {
            "repository": repository, "pr_number": pull["number"], "head_sha": pull["headRefOid"],
            "is_draft": pull["isDraft"], "state": pull["state"].lower(), "is_fork": pull["isCrossRepository"],
            "labels": [node["name"] for node in pull["labels"]["nodes"]],
            "base_ref": pull["baseRefName"], "open_threads": open_threads,
            "changes_requested": sum(node["state"] == "CHANGES_REQUESTED" for node in reviews["nodes"]),
        }
    except (KeyError, TypeError, AttributeError, ValueError, OSError, subprocess.SubprocessError) as error:
        raise Refused("live_state_unavailable", f"GitHub did not return complete state ({type(error).__name__})") from error


def refusals(item: dict, live: dict, content: dict) -> list[dict]:
    found = []

    def refuse(code, message):
        found.append({"code": code, "message": message, "next_action": NEXT[code]})

    if live["state"] != "open":
        refuse("pr_closed", f"the pull request is {live['state']}")
    if live["is_draft"] is not False:
        refuse("pr_draft", "the pull request is a draft")
    if live["is_fork"] is not False:
        refuse("fork_refused", "the pull request comes from a fork")
    if live["base_ref"] != "main":
        refuse("wrong_base", f"the pull request targets {live['base_ref']}")
    if live["changes_requested"]:
        refuse("changes_requested", f"{live['changes_requested']} reviewers with write access request changes")
    if live["open_threads"]:
        refuse("findings_open", f"{live['open_threads']} review threads are unresolved")
    if content["parents"] != [item["base_sha"]]:
        refuse("group_unsupported", "the integration commit is not one squash commit on the event's base")
    elif content["expected_tree"] != content["tree"]:
        refuse("content_mismatch", "the integration tree is not the live head merged into its base")
    return found


def git(*args: str) -> str:
    result = subprocess.run(["git", *args], capture_output=True, text=True)
    if result.returncode:
        raise Refused("live_state_unavailable", f"git {args[0]} failed")
    return result.stdout.strip()


def integration(item: dict, head: str) -> dict:
    """Rebuild the merge. A conflict has no expected tree.

    Git prints a tree for a conflict too. For a binary file it keeps the base's
    version, so that tree can equal an older group's.
    """
    merged = subprocess.run(["git", "merge-tree", "--write-tree", item["base_sha"], head],
                            capture_output=True, text=True)
    if merged.returncode not in (0, 1):
        raise Refused("live_state_unavailable", "git merge-tree failed")
    return {
        "parents": git("rev-list", "--parents", "-n", "1", item["integration_sha"]).split()[1:],
        "tree": git("rev-parse", item["integration_sha"] + "^{tree}"),
        "expected_tree": merged.stdout.strip() if merged.returncode == 0 else None,
    }


def github(owner: str, name: str, number: int, after: str | None) -> dict:
    command = ["gh", "api", "graphql", "-f", f"query={QUERY}", "-f", f"owner={owner}", "-f", f"name={name}",
               "-F", f"number={number}"]
    if after:
        command += ["-f", f"after={after}"]
    return json.loads(subprocess.run(command, capture_output=True, text=True, check=True, timeout=60).stdout)


def observe(event: dict, repository: str, query=github, compose=None) -> dict:
    report = {"schema": "adze.queue-observation.v1", "repository": repository, "group": None, "live": None,
              "content": None, "refusals": []}
    try:
        item = report["group"] = group(event, repository)
        live = report["live"] = live_state(repository, item["number"], query)
        if compose is None:
            # The head can be newer than the checkout. Fetch the exact commit.
            git("fetch", "--no-tags", "--quiet", "origin", live["head_sha"], item["integration_sha"], item["base_sha"])
            compose = integration
        report["content"] = compose(item, live["head_sha"])
        report["refusals"] = refusals(item, live, report["content"])
    except Refused as error:
        report["refusals"].append({"code": error.code, "message": str(error), "next_action": NEXT[error.code]})
    report["decision"] = "refused" if report["refusals"] else "matched"
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", type=Path, default=os.environ.get("GITHUB_EVENT_PATH"))
    parser.add_argument("--repository", default=os.environ.get("GITHUB_REPOSITORY"))
    parser.add_argument("--out", type=Path, required=True, help="Directory for the report and the live state file")
    args = parser.parse_args()
    if not args.event or not re.fullmatch(r"[\w.-]+/[\w.-]+", args.repository or ""):
        parser.error("name the event file and an owner/name repository")
    try:
        event = json.loads(args.event.read_text(encoding="utf-8"))
        event = event if isinstance(event, dict) else {}
    except (OSError, ValueError):
        event = {}
    report = observe(event, args.repository)
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "observation.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if report["live"]:
        fields = ("repository", "pr_number", "head_sha", "is_draft", "state", "is_fork", "labels")
        live = {key: report["live"][key] for key in fields}
        (args.out / "live-state.json").write_text(json.dumps(live, indent=2) + "\n", encoding="utf-8")
    item, live = report["group"] or {}, report["live"] or {}
    print(f"{report['decision']} pr={item.get('number')} H={live.get('head_sha')} G={item.get('integration_sha')} "
          f"base={item.get('base_sha')}")
    for entry in report["refusals"]:
        print(f"refused {entry['code']}: {entry['message']}. Next: {entry['next_action']}")
    return int(bool(report["refusals"]))


if __name__ == "__main__":
    sys.exit(main())

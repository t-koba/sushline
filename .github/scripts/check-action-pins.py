#!/usr/bin/env python3
"""Validate immutable action references and the oracle workflow event contract."""

import re
import subprocess
import sys
from pathlib import Path

WORKFLOW = Path(".github/workflows/ci.yml")
MEASUREMENT_WORKFLOW = Path(".github/workflows/readline-unicode-width.yml")
USES_KEY = re.compile(
    r"^\s*(?:-\s*)?(?:uses|['\"]uses['\"])\s*:|[\[{,]\s*(?:uses|['\"]uses['\"])\s*:"
)
EXPLICIT_KEY = re.compile(r"(?:^|[\[{,])\s*(?:-\s*)?\?")
ESCAPED_QUOTED_KEY = re.compile(
    r'(?:^|[\[{,])\s*(?:-\s*)?"(?:[^"\\]|\\.)*\\(?:[^"\\]|\\.)*"\s*:'
)
ALIAS_KEY = re.compile(r"(?:^|[\[{,])\s*(?:-\s*)?\*[A-Za-z0-9_-]+\s*:")
KEY_PROPERTY = re.compile(r"(?:^|(?<![$\{])[\[{,])\s*(?:-\s*)?(?:&[A-Za-z0-9_-]+|!{1,2}[^\s]+)\s+")
BLOCK_SCALAR_HEADER = re.compile(
    r"^(?P<indent> *)(?P<sequence>-\s+)?[^#\n]*:\s*[|>](?P<modifiers>(?:[+-][1-9]?|[1-9][+-]?))?(?:\s+#.*)?\s*$"
)
USES_LINE = re.compile(r"^\s*(?:-\s*)?uses\s*:\s*(\S+)(?:\s+#\s*(.*))?\s*$")
REMOTE_PIN = re.compile(r"(?:[A-Za-z0-9_.-]+/)+[A-Za-z0-9_.-]+@[0-9a-f]{40}")
LOCAL_ACTION = re.compile(r"\./[^@\s#]+")


def workflow_lines(text):
    """Yield YAML structure, not comments or block-scalar (shell/Python) bodies."""
    # Sequence mapping siblings may indent past the dash but not the scalar body.
    block_parent_indent = None
    block_content_indent = None
    for number, line in enumerate(text.splitlines(), 1):
        indentation = len(line) - len(line.lstrip(" "))
        if block_parent_indent is not None:
            if not line.strip():
                continue
            if block_content_indent is None:
                if indentation > block_parent_indent:
                    block_content_indent = indentation
                    continue
                block_parent_indent = None
            elif indentation >= block_content_indent:
                continue
            else:
                block_parent_indent = None
                block_content_indent = None
        if line.lstrip().startswith("#"):
            continue

        if not line.strip():
            continue
        yield number, line
        block_header = BLOCK_SCALAR_HEADER.fullmatch(line)
        if block_header is not None:
            block_parent_indent = len(block_header.group("indent")) + len(
                block_header.group("sequence") or ""
            )
            modifiers = block_header.group("modifiers") or ""
            indicator = next((int(char) for char in modifiers if char.isdigit()), None)
            block_content_indent = (block_parent_indent + indicator) if indicator else None


def invalid_lines(text):
    invalid = []
    for number, line in workflow_lines(text):
        if (
            EXPLICIT_KEY.search(line)
            or ESCAPED_QUOTED_KEY.search(line)
            or ALIAS_KEY.search(line)
            or KEY_PROPERTY.search(line)
        ):
            invalid.append(number)
        elif USES_KEY.search(line):
            match = USES_LINE.fullmatch(line)
            if match is None:
                invalid.append(number)
            else:
                reference, comment = match.groups()
                if not LOCAL_ACTION.fullmatch(reference) and (
                    not REMOTE_PIN.fullmatch(reference) or not comment or not comment.strip()
                ):
                    invalid.append(number)
    return invalid


REFRESH = "github.event_name == 'workflow_dispatch' && inputs.refresh_upstream_measurements"
REFRESH_IF = "${{ " + REFRESH + " }}"
REFRESH_ALWAYS = "${{ always() && " + REFRESH + " }}"
ORDINARY_IFS = (None, "always()", "${{ !cancelled() }}")
# Exact identities prevent a copied comparison from hiding another agreement.
PRIMARY_PAIRED_MEASUREMENTS = frozenset(
    {
        "Measure filename completion rewrite against the pinned release",
        "Measure filesystem completion export markers against the pinned release",
        "Measure filename stat-path classification against the pinned release",
        "Measure filename entry-rewrite classification against the pinned release",
        "Measure meta-key mode against the pinned release",
        "Measure meta-key gates against the pinned release",
        "Measure pinned History tokenize and argument fixtures",
    }
)
PRIMARY_PIN_VALIDATION_PROBE = "Measure the pinned release's full-file NUL, blank-line, and CRLF rules"
PRIMARY_RUNNER = "Run the optional primary upstream measurements"
PRIMARY_COLLECT = "Collect primary oracle measurement bundle"
PRIMARY_UPLOAD = "Upload primary oracle measurement bundle"
REPLICA_COLLECT = "Collect replica oracle measurement bundle"
REPLICA_UPLOAD = "Upload replica oracle measurement bundle"
PRIMARY_RUNNER_SCRIPT = ".github/scripts/run-oracle-primary-measurements.sh"
COLLECTOR_SCRIPT = ".github/scripts/collect-oracle-measurements.py"
PRIMARY_ARTIFACT = "pinned-readline-${{ env.READLINE_ORACLE_VERSION }}-measurements"
PRIMARY_REFRESH_COMMAND_COUNT = 110
REPLICA_ARTIFACT = "pinned-readline-${{ env.READLINE_ORACLE_VERSION }}-measurements-replica"
ORDINARY_PROBE_STEPS = PRIMARY_PAIRED_MEASUREMENTS | frozenset(
    {
        PRIMARY_PIN_VALIDATION_PROBE,
        "Compare pinned History tokenize report with Rust word selection",
        "Validate inputrc include-path probe Python syntax",
        "Record display-matches hook input against the pinned release",
    }
)
ORDINARY_SCRIPT_STEPS = ORDINARY_PROBE_STEPS | frozenset(
    {"Install the pinned Readline release"}
)
REQUIRED_PRIMARY_REFRESH_PROBES = frozenset(
    {
        "bash .github/scripts/readline-installed-default.sh",
        "bash .github/scripts/readline-output-stream-pinned.sh",
        "bash .github/scripts/readline-literal-prompt.sh",
        "bash .github/scripts/readline-event-hook.sh",
        "bash .github/scripts/readline-input-available.sh",
        "bash .github/scripts/readline-input-window.sh",
        "bash .github/scripts/readline-termios.sh",
        "bash .github/scripts/history-range.sh",
        "bash .github/scripts/history-timestamp.sh",
        "bash .github/scripts/history-position.sh",
        "bash .github/scripts/history-expansion.sh",
        "bash .github/scripts/readline-sigint.sh",
        "bash .github/scripts/readline-sigwinch.sh",
        "bash .github/scripts/readline-sigquit.sh",
        "bash .github/scripts/readline-paste.sh",
        "bash .github/scripts/readline-include-users.sh",
        "bash .github/scripts/readline-include-cycle.sh",
        "bash .github/scripts/history-import-cursor.sh",
        "bash .github/scripts/history-multiline-blank.sh primary",
        "bash .github/scripts/readline-history-truncate.sh primary no-lf-only",
        "python3 .github/scripts/readline-timeout-change.py",
        "python3 .github/scripts/readline-crlf-set-value.py",
        "bash .github/scripts/readline-history-quick-substitution.sh",
        "bash .github/scripts/readline-include-paths.sh",
    }
)
REQUIRED_REPLICA_SCRIPTS = frozenset(
    {
        "bash .github/scripts/readline-include-depth.sh",
        "bash .github/scripts/readline-horizontal-render.sh",
        "bash .github/scripts/readline-unicode-width.sh",
        "bash .github/scripts/readline-inputrc-variable-rhs.sh",
        "bash .github/scripts/readline-invalid-history-search.sh",
        "bash .github/scripts/readline-stream-eof.sh",
        "bash .github/scripts/readline-history-truncate.sh",
        "bash .github/scripts/history-append.sh",
        "bash .github/scripts/history-write-mode.sh",
        "bash .github/scripts/history-multiline-limit.sh",
        "bash .github/scripts/history-joined-eof.sh",
        "bash .github/scripts/history-expand-reuse.sh",
        "bash .github/scripts/history-search-offset.sh",
        "bash .github/scripts/history-search-offset.sh replica nul-query",
    }
)
REQUIRED_REPLICA_AGREEMENTS = frozenset(
    {
        "Require primary and fresh-replica History NUL query agreement",
        "Require primary and fresh-replica shorter application-name prefix agreement",
        "Require primary and fresh-replica inputrc application-name strict-prefix agreement",
        "Require primary and fresh-replica reverse inputrc application-name casing agreement",
        "Require primary and fresh-replica inputrc application-name casing agreement",
        "Require primary and fresh-replica inputrc version inequality agreement",
        "Require primary and fresh-replica inputrc version equality agreement",
        "Require primary and fresh-replica inputrc version double-equality agreement",
        "Require primary and fresh-replica inputrc vi-mode fixture agreement",
        "Require primary and fresh-replica inputrc conditions agreement",
        "Require primary and fresh-replica inputrc variable RHS agreement",
    }
)
REPLICA_COMPARISON_PREFIXES = (
    "diff -u ",
    'if observations(primary, b"primary") != observations(replica, b"replica"):',
)
# The honest minimum Rust version: history uses `std::fs::File::lock`/`unlock`
# (stabilized in 1.89.0), so the MSRV job pins toolchain 1.89.0 through the
# same action revision as the stable jobs and preserves WASI and Windows builds.
MSRV_TOOLCHAIN = "1.89.0"
RUST_TOOLCHAIN_PIN = "dtolnay/rust-toolchain@b725eda525362e7cf34af9a7243cac1e3f01a7ec"
CHECKOUT_PIN = "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1"
MSRV_TEST_RUN = "cargo test --workspace --locked --no-default-features"
MSRV_WASI_RUN = "cargo check -p sushline-readline --lib --no-default-features --locked --target wasm32-wasip1"
MSRV_WASI_NAME = "Compile the no-locale fallback for WASI"
MSRV_WINDOWS_RUN = "cargo check -p sushline-readline --lib --no-default-features --locked --target x86_64-pc-windows-gnu"
MSRV_WINDOWS_NAME = "Compile the Windows library at MSRV"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sections(lines, pattern):
    starts = [i for i, line in enumerate(lines) if re.fullmatch(pattern, line)]
    return [lines[start:end] for start, end in zip(starts, starts[1:] + [len(lines)])]


def fields(lines, indent):
    result = {}
    for line in lines:
        if len(line) - len(line.lstrip()) != indent:
            continue
        key, separator, value = line.strip().partition(":")
        require(separator and re.fullmatch(r"[A-Za-z_][\w-]*", key),
                f"Unsupported workflow mapping: {line}")
        require(key not in result, f"Duplicate workflow key: {line}")
        result[key] = value.strip()
    return result


def step_fields(block):
    # Only the checked-in block mapping layout is supported, not arbitrary YAML.
    return fields(["        " + block[0][8:]] + block[1:], 8)


def required_step(steps, name):
    matches = [step for step in steps if step.get("name") == name]
    require(len(matches) == 1, f"Expected one step: {name}")
    return matches[0]


def require_replica_comparison(text, name):
    lines = text.splitlines()
    starts = [i for i, line in enumerate(lines) if line == f"      - name: {name}"]
    require(len(starts) == 1, f"Expected one replica agreement step: {name}")
    start = starts[0]
    end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("      - ")),
               len(lines))
    comparisons = [
        line.strip() for line in lines[start:end]
        if any(line.strip().startswith(prefix) for prefix in REPLICA_COMPARISON_PREFIXES)
    ]
    require(len(comparisons) == 1,
            f"Expected one primary/replica comparison command: {name}")


def check_msrv(text, job, blocks, steps):
    # The MSRV job pins toolchain 1.89.0 (File::lock/unlock) through the same
    # action revision as the stable jobs and preserves the WASI target check.
    require(steps[0].get("uses") == CHECKOUT_PIN,
            "MSRV checkout must use the pinned checkout action")
    require(steps[1].get("uses") == RUST_TOOLCHAIN_PIN,
            "MSRV job must use the pinned toolchain action")
    with_fields = fields(blocks[1][1:], 10)
    require(with_fields.get("toolchain") == MSRV_TOOLCHAIN,
            "MSRV job must select toolchain 1.89.0")
    require(with_fields.get("targets") == "wasm32-wasip1,x86_64-pc-windows-gnu",
            "MSRV job must preserve the WASI and Windows targets")
    require("components" not in with_fields,
            "MSRV job must not install stable-only components")
    require(steps[2].get("run") == MSRV_TEST_RUN,
            "MSRV job must repeat the no-default-features workspace tests")
    require(steps[3].get("name") == MSRV_WASI_NAME,
            "MSRV job must preserve the target-specific WASI check")
    require(steps[3].get("run") == MSRV_WASI_RUN,
            "MSRV job must preserve the target-specific WASI check")
    require(steps[4].get("name") == MSRV_WINDOWS_NAME,
            "MSRV job must compile the Windows library")
    require(steps[4].get("run") == MSRV_WINDOWS_RUN,
            "MSRV job must compile the Windows library at the minimum version")


def step_block(blocks, steps, name):
    step = required_step(steps, name)
    block = next(block for block, candidate in zip(blocks, steps)
                 if candidate.get("name") == name)
    return step, fields(block[1:], 10)


def check_primary_runner_text(text):
    commands = []
    setup = []
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line in ("set -euo pipefail", 'cd "$(dirname "$0")/../.."'):
            setup.append(line)
            continue
        match = re.fullmatch(r"(?:bash|python3) (\.github/scripts/[\w./-]+)(?: .*)?", line)
        require(match is not None, f"Unsupported primary runner command: {line}")
        require(Path(match.group(1)).is_file(),
                f"Missing primary runner probe: {match.group(1)}")
        commands.append(line)
    require(setup == ["set -euo pipefail", 'cd "$(dirname "$0")/../.."'],
            "Primary runner must set strict mode and the repository root")
    for command in REQUIRED_PRIMARY_REFRESH_PROBES:
        require(command in commands,
                f"Primary runner must keep required probe: {command}")
    require(len(commands) == PRIMARY_REFRESH_COMMAND_COUNT,
            f"Primary runner must keep {PRIMARY_REFRESH_COMMAND_COUNT} refresh commands")


def check_routes(text):
    lines = [line.split(" #", 1)[0].rstrip() for _, line in workflow_lines(text)]
    # Fail closed on alternate YAML spellings rather than pretending to parse YAML.
    require(all(re.fullmatch(r" *(?:- )?(?:[A-Za-z_][\w-]*:.*|\S+)", line)
                for line in lines), "Use plain block mappings for workflow routing")
    top = sections(lines, r"[A-Za-z_][\w-]*:.*")
    triggers = [block for block in top if block[0] == "on:"]
    require(len(triggers) == 1, "Expected one event mapping")
    require([line for line in triggers[0] if not line.startswith("        description:")] == [
        "on:", "  push:", "    branches-ignore:", "      - mizu",
        "    tags:", "      - '**'", "  pull_request:", "  workflow_dispatch:",
        "    inputs:", "      refresh_upstream_measurements:",
        "        type: boolean", "        default: false",
    ], "Preserve push (except mizu), tag, PR and opt-in dispatch triggers")
    job_roots = [block for block in top if block[0] == "jobs:"]
    require(len(job_roots) == 1, "Expected one jobs mapping")
    jobs = sections(job_roots[0][1:], r"  [\w-]+:")
    require([job[0] for job in jobs] == [
        "  check:", "  msrv:", "  windows-terminal:", "  oracle:",
        "  oracle-measurements-replica:",
    ], "Preserve ordinary jobs, the MSRV job and the fresh-runner replica")
    for job in jobs:
        name = job[0].strip(": ")
        config = fields(job[1:], 4)
        is_replica = name == "oracle-measurements-replica"
        require(config.get("if") == (REFRESH_IF if is_replica else None),
                f"Incorrect job route: {name}")
        require(config.get("needs") == ("oracle" if is_replica else None),
                f"Incorrect job dependency: {name}")
        require("continue-on-error" not in config and "strategy" not in config,
                f"Job must remain required and single-runner: {name}")
        blocks = sections(job, r"      - (?:name|uses|run):.*")
        require(blocks and sum(line.startswith("      - ") for line in job) == len(blocks),
                f"Use block mapping steps: {name}")
        steps = [step_fields(block) for block in blocks]
        for block, step in zip(blocks, steps):
            require("continue-on-error" not in step, f"Step must fail on error: {step}")
            condition = step.get("if")
            allowed = ORDINARY_IFS if name == "oracle" else (None, "always()")
            if name == "oracle":
                allowed += (REFRESH_IF, REFRESH_ALWAYS)
            require(condition in allowed, f"Unsupported step route in {name}: {step}")
            if "actions/checkout@" in step.get("uses", "") and name.startswith("oracle"):
                require(fields(block[1:], 10).get("ref") == "${{ github.sha }}",
                        "Oracle runners must check out github.sha")
            if "actions/upload-artifact@" in step.get("uses", ""):
                require(fields(block[1:], 10).get("if-no-files-found") == "error",
                        f"Missing reports must fail: {step.get('name')}")
        if name == "msrv":
            check_msrv(text, job, blocks, steps)
        elif name == "oracle":
            for title in (
                "Install the pinned Readline release",
                "Install the pinned bash oracle host",
                "Run the oracle suite",
            ):
                require(required_step(steps, title).get("if") is None,
                        f"Ordinary oracle setup must stay unconditional: {title}")
            for title in ORDINARY_PROBE_STEPS:
                require(required_step(steps, title).get("if") is None,
                        f"Required ordinary probe must stay in the routine gate: {title}")
            runner, _ = step_block(blocks, steps, PRIMARY_RUNNER)
            require(runner.get("if") == REFRESH_IF,
                    "Primary measurement runner must be refresh-only")
            require(runner.get("run") == "bash " + PRIMARY_RUNNER_SCRIPT,
                    "Primary measurement runner must invoke the shared runner script")
            collect, _ = step_block(blocks, steps, PRIMARY_COLLECT)
            require(collect.get("if") == REFRESH_ALWAYS,
                    "Primary bundle collection must run after refresh")
            require(collect.get("run") ==
                    'python3 ' + COLLECTOR_SCRIPT +
                    ' primary "$RUNNER_TEMP/sushline-oracle-measurements"',
                    "Primary bundle collection must use the shared collector")
            upload, upload_options = step_block(blocks, steps, PRIMARY_UPLOAD)
            require(upload.get("if") == REFRESH_ALWAYS,
                    "Primary bundle upload must run after refresh")
            require(upload.get("uses", "").startswith("actions/upload-artifact@"),
                    "Primary bundle upload must use the pinned upload action")
            require(upload_options.get("name") == PRIMARY_ARTIFACT
                    and upload_options.get("path") ==
                    "${{ runner.temp }}/sushline-oracle-measurements/",
                    "Primary bundle upload contract changed")
            refresh_steps = [step for step in steps
                             if step.get("if") in (REFRESH_IF, REFRESH_ALWAYS)]
            require({step.get("name") for step in refresh_steps} ==
                    {PRIMARY_RUNNER, PRIMARY_COLLECT, PRIMARY_UPLOAD}
                    and len(refresh_steps) == 3,
                    "Optional primary steps must run only through the one runner and bundle")
            uploads = [step for step in steps
                       if step.get("uses", "").startswith("actions/upload-artifact@")]
            require([step.get("name") for step in uploads] == [PRIMARY_UPLOAD],
                    "Primary reports must upload as one bundle")
            for step in steps:
                title = step.get("name", "")
                if title.startswith("Measure "):
                    require(title in ORDINARY_PROBE_STEPS,
                            f"Optional measurement must run through the primary runner: {title}")
                if ".github/scripts/" in step.get("run", ""):
                    if title in (PRIMARY_RUNNER, PRIMARY_COLLECT):
                        require(step.get("if") in (REFRESH_IF, REFRESH_ALWAYS),
                                f"Refresh script step must stay refresh-only: {title}")
                    else:
                        require(title in ORDINARY_SCRIPT_STEPS
                                and step.get("if") is None,
                                f"Probe scripts must be ordinary paired probes or refresh-only: {title}")
            positions = {step.get("name"): index for index, step in enumerate(steps)}
            require(positions["Install the pinned Readline release"]
                    < positions["Install the pinned bash oracle host"]
                    < positions["Run the oracle suite"]
                    < positions[PRIMARY_RUNNER]
                    < positions[PRIMARY_COLLECT]
                    < positions[PRIMARY_UPLOAD],
                    "Pinned oracle setup must precede the suite and optional bundle")
            require(positions["Measure pinned History tokenize and argument fixtures"]
                    < positions["Compare pinned History tokenize report with Rust word selection"],
                    "History tokenize measurement must precede its Rust differential")
            check_primary_runner_text(
                Path(PRIMARY_RUNNER_SCRIPT).read_text(encoding="utf-8"))
            require(Path(COLLECTOR_SCRIPT).is_file(),
                    "Missing shared oracle measurement collector")
        elif is_replica:
            measurements = [step for step in steps
                            if step.get("run", "").startswith("bash .github/scripts/")]
            require(measurements and all("if" not in step for step in measurements),
                    "Fresh-runner measurements must be required and unconditional")
            measured = " ".join(step.get("run", "") for step in measurements)
            for script in REQUIRED_REPLICA_SCRIPTS:
                require(script in measured,
                        f"Missing required fresh-runner measurement: {script}")
            collect, _ = step_block(blocks, steps, REPLICA_COLLECT)
            require(collect.get("if") == "always()"
                    and collect.get("run") ==
                    'python3 ' + COLLECTOR_SCRIPT +
                    ' replica "$RUNNER_TEMP/sushline-oracle-measurements-replica"',
                    "Replica bundle collection must use the shared collector")
            upload, upload_options = step_block(blocks, steps, REPLICA_UPLOAD)
            require(upload.get("if") == "always()"
                    and upload.get("uses", "").startswith("actions/upload-artifact@")
                    and upload_options.get("name") == REPLICA_ARTIFACT
                    and upload_options.get("path") ==
                    "${{ runner.temp }}/sushline-oracle-measurements-replica/",
                    "Replica bundle upload contract changed")
            uploads = [step for step in steps
                       if step.get("uses", "").startswith("actions/upload-artifact@")]
            require([step.get("name") for step in uploads] == [REPLICA_UPLOAD],
                    "Replica reports must upload as one bundle")
            agreements = [step for step in steps
                          if step.get("name", "").startswith("Require primary and fresh-replica")]
            names = [step.get("name") for step in agreements]
            require(set(names) == REQUIRED_REPLICA_AGREEMENTS
                    and len(names) == len(REQUIRED_REPLICA_AGREEMENTS)
                    and all("run" in step and "if" not in step for step in agreements),
                    "Expected each required replica agreement check once and unconditionally")
            for step in agreements:
                require_replica_comparison(text, step["name"])
            download_name = "Download the primary inputrc variable RHS report"
            download, download_options = step_block(blocks, steps, download_name)
            require(download.get("if") is None
                    and download.get("uses", "").startswith("actions/download-artifact@")
                    and download_options.get("name") == PRIMARY_ARTIFACT,
                    "Replica must download the primary bundle")
    # The stable jobs keep the pinned stable toolchain action, while the MSRV
    # job pins toolchain 1.89.0 through the same action revision and preserves
    # the target-specific WASI check in both check and msrv.
    require(text.count(RUST_TOOLCHAIN_PIN + " # stable") == 3,
            "Stable jobs must keep the pinned stable toolchain action")
    require(text.count(RUST_TOOLCHAIN_PIN + " # " + MSRV_TOOLCHAIN) == 1,
            "MSRV job must pin toolchain 1.89.0 through the stable action revision")
    require(text.count("toolchain: " + MSRV_TOOLCHAIN) == 1,
            "MSRV job must select toolchain 1.89.0")
    require(text.count(MSRV_WASI_RUN) == 2,
            "Preserve the target-specific WASI check in check and msrv")
    require(text.count(MSRV_WINDOWS_RUN) == 1,
            "Preserve the MSRV Windows target compile check")
    require("1.85.0" not in text,
            "MSRV job must not reference toolchain 1.85.0")
    # The mixed block stays ordinary; only its raw GNU probes are opt-in.
    require(text.count('          if [ "' + REFRESH_IF + '" = true ]; then\n') == 1,
            "Preserve the mixed full-file raw-probe refresh gate")


READLINE_IDENTITY_KEYS = (
    "READLINE_ORACLE_VERSION",
    "READLINE_ORACLE_PATCHLEVEL",
    "READLINE_ORACLE_SHA256",
    "READLINE_ORACLE_CONFIGURE_FLAGS",
)


def workflow_env_fields(text):
    lines = [line.split(" #", 1)[0].rstrip() for _, line in workflow_lines(text)]
    env_blocks = [block for block in sections(lines, r"[A-Za-z_][\w-]*:.*")
                  if block[0] == "env:"]
    require(len(env_blocks) == 1, "Expected one workflow environment mapping")
    return fields(env_blocks[0][1:], 2)


def readline_cache_keys(text):
    return [line.strip().partition(":")[2].strip()
            for line in text.splitlines() if line.strip().startswith("key: readline-")]


def check_measurement_workflow(text, ci_text):
    lines = [line.split(" #", 1)[0].rstrip() for _, line in workflow_lines(text)]
    require(lines[0] == "name: readline-unicode-width",
            "The named Unicode measurement workflow must retain its dispatch name")
    top = sections(lines, r"[A-Za-z_][\w-]*:.*")
    triggers = [block for block in top if block[0] == "on:"]
    require(len(triggers) == 1 and triggers[0] == ["on:", "  workflow_dispatch:"],
            "The Unicode measurement workflow must be dispatch-only with no inputs")
    job_roots = [block for block in top if block[0] == "jobs:"]
    require(len(job_roots) == 1
            and [job[0] for job in sections(job_roots[0][1:], r"  [\w-]+:")]
                == ["  primary:", "  replica:"],
            "Require one primary and one fresh-runner Unicode report")
    ci_identity = workflow_env_fields(ci_text)
    report_identity = workflow_env_fields(text)
    require(all(report_identity.get(key) == ci_identity.get(key)
                for key in READLINE_IDENTITY_KEYS),
            "Named workflow must use the pinned CI Readline oracle identity")
    ci_keys, report_keys = readline_cache_keys(ci_text), readline_cache_keys(text)
    require(len(ci_keys) == 2 and len(set(ci_keys)) == 1
            and report_keys == ci_keys,
            "Both Unicode runners must restore the exact CI Readline cache")
    for required, count, message in (
        ("run: bash .github/scripts/install-readline-oracle.sh", 2,
         "Install the pinned Readline once in each runner"),
        ("run: bash .github/scripts/readline-unicode-width.sh", 2,
         "Measure Unicode widths once in each runner"),
        ("ref: ${{ github.sha }}", 2, "Check out the dispatched commit in both runners"),
        ("uses: actions/upload-artifact@", 2, "Retain both Unicode reports"),
        ("if: always()", 2, "Retain reports even after a failed measurement"),
        ("if-no-files-found: error", 2, "Require both reports"),
    ):
        require(text.count(required) == count, message)
    require(text.count("uses: actions/cache@") == 1
            and text.count("uses: actions/cache/restore@") == 1
            and "    needs: primary\n" in text
            and "          fail-on-cache-miss: true\n" in text,
            "The independent runner must depend on and restore the primary cache")


def measurement_self_test(text, ci_text):
    check_measurement_workflow(text, ci_text)
    mutations = (
        ("  workflow_dispatch:\n", "  push:\n", "dispatch-only"),
        ("name: readline-unicode-width", "name: ci", "dispatch name"),
        ("    needs: primary", "    needs: other", "runner must depend"),
        ("        run: bash .github/scripts/readline-unicode-width.sh\n", "", "Measure Unicode"),
        ("          ref: ${{ github.sha }}", "          ref: alpha", "Check out"),
        ('  READLINE_ORACLE_VERSION: "8.3"',
         '  READLINE_ORACLE_VERSION: "8.4"', "identity"),
    )
    for old, new, diagnostic in mutations:
        require(old in text, f"Missing Unicode workflow mutation target: {old}")
        try:
            check_measurement_workflow(text.replace(old, new, 1), ci_text)
        except ValueError as error:
            require(diagnostic in str(error),
                    f"Unexpected Unicode route failure for {old!r}: {error}")
        else:
            raise ValueError(f"Accepted Unicode workflow regression: {old} -> {new}")


def self_test():
    subprocess.run([sys.executable, COLLECTOR_SCRIPT, "--self-test"], check=True)
    sha = "a" * 40
    accepted = (
        f"uses: actions/checkout@{sha} # v5\n",
        f"  - uses: actions/cache/restore@{sha} # v5\n",
        "  - uses: ./.github/actions/check\n",
        "# uses: actions/checkout@v5\n",
        "run: echo uses: actions/checkout@v5\n",
        "run: |\n  ? SIG_IGN : application_sigint;\n",
        "steps:\n  - run: |\n      uses: echo-only\n",
        "steps:\n  - run: |2\n        cat <<'EOF'\n      uses: echo-only\n      EOF\n",
    )
    for sample in accepted:
        if invalid_lines(sample):
            raise ValueError

    rejected = (
        "uses: actions/checkout@v5 # v5\n",
        "  - uses: actions/checkout@v5 # v5\n",
        f"uses: actions/checkout@{'a' * 39} # v5\n",
        f"uses: actions/checkout@{sha}\n",
        "uses: ${{ matrix.action }} # v5\n",
        f"'uses': actions/checkout@{sha} # v5\n",
        "steps: [{uses: actions/checkout@v5}]\n",
        "? uses\n: actions/checkout@v5\n",
        "steps:\n  - name: |\n      Example\n    uses: actions/checkout@v5\n",
        "steps:\n  - name: |2\n        Example\n    uses: actions/checkout@v5\n",
        "steps:\n  - name: |\n    uses: actions/checkout@v5\n",
        "steps: [{? uses: actions/checkout@v5}]\n",
        r'"us\u0065s": actions/checkout@v5' + "\n",
        r'steps: [{"us\u0065s": actions/checkout@v5}]' + "\n",
        r'? "us\u0065s"' + "\n: actions/checkout@v5\n",
        "steps: [{*action: actions/checkout@v5}]\n",
        "&action uses: actions/checkout@v5\n",
        "!!str uses: actions/checkout@v5\n",
        "uses: docker://alpine:3.20\n",
    )
    for sample in rejected:
        if not invalid_lines(sample):
            raise ValueError


def route_self_test(text):
    # Exercise the actual workflow, not a second hand-maintained step fixture.
    check_routes(text)
    check_routes(text.replace("on:\n", "# routing comment\non:\n", 1).replace(
        "          set -euo pipefail\n",
        "          set -euo pipefail\n          # if: false\n          echo 'if: false'\n", 1))
    mutations = (
        ("      - mizu\n", "      - alpha\n", "triggers"),
        ("  pull_request:\n", "", "triggers"),
        ("    tags:\n      - '**'\n", "", "triggers"),
        ("        default: false", "        default: true", "triggers"),
        ("  oracle:\n", "  oracle:\n    if: " + REFRESH_IF + "\n", "job route"),
        ("      - name: Run the optional primary upstream measurements\n"
         "        if: " + REFRESH_IF + "\n",
         "      - name: Run the optional primary upstream measurements\n",
         "refresh-only"),
        ("      - name: Run the optional primary upstream measurements\n"
         "        if: " + REFRESH_IF,
         "      - name: Run the optional primary upstream measurements\n"
         "        if: ${{ inputs.refresh_upstream_measurements }}",
         "step route"),
        ("        run: bash .github/scripts/run-oracle-primary-measurements.sh\n",
         "        run: bash .github/scripts/other.sh\n",
         "shared runner script"),
        ("      - name: Measure pinned History tokenize and argument fixtures\n"
         "        run: bash .github/scripts/history-tokenize.sh primary\n",
         "      - name: Measure pinned History tokenize and argument fixtures\n"
         "        if: " + REFRESH_IF + "\n"
         "        run: bash .github/scripts/history-tokenize.sh primary\n",
         "Required ordinary probe"),
        ("      - name: Run the oracle suite\n",
         "      - name: Run the oracle suite\n        if: " + REFRESH_IF + "\n",
         "Ordinary oracle setup"),
        ("      - name: Install the pinned Readline release\n",
         "      - name: Install the pinned Readline release\n        if: always()\n",
         "Ordinary oracle setup"),
        ("      - name: Collect primary oracle measurement bundle\n"
         "        if: " + REFRESH_ALWAYS,
         "      - name: Collect primary oracle measurement bundle\n"
         "        if: " + REFRESH_IF,
         "Primary bundle collection"),
        ("      - name: Collect primary oracle measurement bundle\n",
         "      - name: Collect primary oracle reports\n",
         "Expected one step: Collect primary oracle measurement bundle"),
        ('        run: python3 .github/scripts/collect-oracle-measurements.py primary '
         '"$RUNNER_TEMP/sushline-oracle-measurements"\n',
         '        run: python3 .github/scripts/collect-oracle-measurements.py replica '
         '"$RUNNER_TEMP/sushline-oracle-measurements"\n',
         "shared collector"),
        ("      - name: Upload primary oracle measurement bundle\n"
         "        if: " + REFRESH_ALWAYS,
         "      - name: Upload primary oracle measurement bundle\n"
         "        if: " + REFRESH_IF,
         "Primary bundle upload"),
        ("          name: pinned-readline-${{ env.READLINE_ORACLE_VERSION }}-measurements\n",
         "          name: pinned-readline-${{ env.READLINE_ORACLE_VERSION }}-other\n",
         "Primary bundle upload contract"),
        ("          path: ${{ runner.temp }}/sushline-oracle-measurements/\n",
         "          path: ${{ runner.temp }}/sushline-oracle-measurements-other/\n",
         "Primary bundle upload contract"),
        ('if [ "' + REFRESH_IF + '" = true ]; then', 'if true; then', "raw-probe"),
        ("\n    if: " + REFRESH_IF + "\n", "\n", "job route"),
        ("    needs: oracle", "    needs: check", "job dependency"),
        ("        run: bash .github/scripts/history-search-offset.sh replica nul-query\n",
         "        if: always()\n"
         "        run: bash .github/scripts/history-search-offset.sh replica nul-query\n",
         "unconditional"),
        ("        run: bash .github/scripts/readline-include-depth.sh\n",
         "        run: echo skipped\n",
         "Missing required fresh-runner measurement"),
        ("      - name: Collect replica oracle measurement bundle\n"
         "        if: always()\n",
         "      - name: Collect replica oracle measurement bundle\n",
         "Replica bundle collection"),
        ('        run: python3 .github/scripts/collect-oracle-measurements.py replica '
         '"$RUNNER_TEMP/sushline-oracle-measurements-replica"\n',
         '        run: python3 .github/scripts/collect-oracle-measurements.py primary '
         '"$RUNNER_TEMP/sushline-oracle-measurements-replica"\n',
         "Replica bundle collection"),
        ("          name: pinned-readline-${{ env.READLINE_ORACLE_VERSION }}-measurements-replica\n",
         "          name: pinned-readline-${{ env.READLINE_ORACLE_VERSION }}-replica-other\n",
         "Replica bundle upload contract"),
        ("      - name: Require primary and fresh-replica History NUL query agreement\n",
         "      - name: Require primary and fresh-replica History NUL query agreement\n"
         "        if: false\n", "step route"),
        ("        run: bash .github/scripts/history-search-offset.sh replica nul-query",
         "        continue-on-error: true\n"
         "        run: bash .github/scripts/history-search-offset.sh replica nul-query",
         "fail on error"),
        ("          if-no-files-found: error", "          if-no-files-found: warn",
         "Missing reports"),
        ("          ref: ${{ github.sha }}", "          ref: alpha", "github.sha"),
        ("    needs: oracle", "    needs: oracle\n    needs: check",
         "Duplicate workflow key"),
        ("  msrv:\n", "  msrv-old:\n", "MSRV job"),
        ("toolchain: 1.89.0", "toolchain: 1.85.0", "MSRV job must select"),
        (RUST_TOOLCHAIN_PIN + " # 1.89.0", RUST_TOOLCHAIN_PIN + " # 1.89.1",
         "MSRV job must pin"),
        (RUST_TOOLCHAIN_PIN + " # stable", RUST_TOOLCHAIN_PIN + " # pinned",
         "Stable jobs must keep"),
        (MSRV_WASI_RUN, "cargo check -p sushline-readline --lib --locked",
         "WASI"),
        ("targets: wasm32-wasip1,x86_64-pc-windows-gnu", "targets: wasm32-wasip1",
         "WASI and Windows targets"),
        (MSRV_WINDOWS_RUN, "cargo check -p sushline-readline --lib --locked",
         "Windows"),
    )
    for old, new, diagnostic in mutations:
        require(old in text, f"Missing mutation target: {old}")
        try:
            check_routes(text.replace(old, new, 1))
        except ValueError as error:
            require(diagnostic in str(error), f"Unexpected mutation failure for {old!r}: {error}")
        else:
            raise ValueError(f"Accepted routing regression: {old} -> {new}")

    lines = text.splitlines(keepends=True)

    def agreement_block(title):
        start = next(i for i, line in enumerate(lines)
                    if line == f"      - name: {title}\n")
        end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("      - ")),
                   len(lines))
        return "".join(lines[start:end])

    nul_check = "Require primary and fresh-replica History NUL query agreement"
    shorter_check = "Require primary and fresh-replica shorter application-name prefix agreement"
    nul_block = agreement_block(nul_check)
    shorter_block = agreement_block(shorter_check)
    no_op_block = f"      - name: {nul_check}\n        run: echo no-op\n"
    for mutation, description in (
        (text.replace(nul_block, "", 1), "deletion"),
        (text.replace(nul_block, shorter_block, 1), "duplicate substitution"),
        (text.replace(nul_block, no_op_block, 1), "no-op command"),
    ):
        try:
            check_routes(mutation)
        except ValueError as error:
            expected = ("Expected one primary/replica comparison command"
                        if description == "no-op command"
                        else "Expected each required replica agreement check once")
            require(expected in str(error),
                    f"Unexpected agreement {description} failure: {error}")
        else:
            raise ValueError(f"Accepted agreement-check {description}: {nul_check}")


    runner_text = Path(PRIMARY_RUNNER_SCRIPT).read_text(encoding="utf-8")
    check_primary_runner_text(runner_text)
    for old, new, diagnostic in (
        ("bash .github/scripts/readline-installed-default.sh\n", "",
         "required probe"),
        ("bash .github/scripts/history-append.sh primary\n", "",
         "110 refresh commands"),
        ("set -euo pipefail\n", "set +e\n",
         "Unsupported primary runner command"),
        ("bash .github/scripts/readline-installed-default.sh",
         "bash .github/scripts/missing-probe.sh",
         "Missing primary runner probe"),
    ):
        require(old in runner_text, f"Missing runner mutation target: {old}")
        try:
            check_primary_runner_text(runner_text.replace(old, new, 1))
        except ValueError as error:
            require(diagnostic in str(error),
                    f"Unexpected runner mutation failure for {old!r}: {error}")
        else:
            raise ValueError(f"Accepted primary runner regression: {old} -> {new}")

def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
    elif sys.argv[1:]:
        raise ValueError

    workflow_paths = sorted(Path(".github/workflows").glob("*.yml"))
    require(WORKFLOW in workflow_paths, "Missing primary CI workflow")
    require(MEASUREMENT_WORKFLOW in workflow_paths,
            "Missing named Unicode measurement workflow")
    texts = {}
    for workflow in workflow_paths:
        text = workflow.read_text(encoding="utf-8")
        texts[workflow] = text
        lines = invalid_lines(text)
        if lines:
            joined = ", ".join(str(line) for line in lines)
            print(f"Non-immutable or unsupported action reference in {workflow}: "
                  f"line(s) {joined}", file=sys.stderr)
            return 1
    check_routes(texts[WORKFLOW])
    check_measurement_workflow(texts[MEASUREMENT_WORKFLOW], texts[WORKFLOW])
    if sys.argv[1:] == ["--self-test"]:
        route_self_test(texts[WORKFLOW])
        measurement_self_test(texts[MEASUREMENT_WORKFLOW], texts[WORKFLOW])
    print("Workflow action pins and oracle event routes are valid.")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:
        print(f"Workflow validation failed: {error}", file=sys.stderr)
        sys.exit(1)

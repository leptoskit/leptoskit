#!/usr/bin/env python3
"""Send a private TLS SMTP audit notification when Cloud runtime env vars change.

Reads credentials and non-secret event metadata exclusively from mode-0600 JSON
files (never CLI arguments or environment variables), enforces strict TLS
(`smtps://` or `smtp://` with `tls=required`), validates all changed env var
names against the fixed allowlist, and never prints credentials or secret values
to stdout or stderr.
"""

from __future__ import annotations

import email.message
import json
import os
import re
import smtplib
import ssl
import stat
import sys
import urllib.parse

ALLOWED_ENV_VARS = frozenset(
    {
        "LEPTOSKIT_CLOUD_AUTH_KEYS",
        "LEPTOSKIT_CLOUD_VAULT_KEYS",
        "LEPTOSKIT_CLOUD_SMTP_URL",
        "LEPTOSKIT_CLOUD_MAIL_FROM",
        "LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID",
        "LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY",
    }
)

RECIPIENT_RE = re.compile(r"^[^@\s<>]+@[^@\s<>]+\.[^@\s<>]+$")
SINGLE_LINE_RE = re.compile(r"^[^\r\n]*$")


def fail(message: str) -> None:
    print(f"notify_cloud_secret_change: {message}", file=sys.stderr)
    sys.exit(1)


def read_private_json(path: str, label: str, require_0600: bool) -> dict:
    try:
        st = os.stat(path)
    except OSError:
        fail(f"cannot stat {label} file")
    if require_0600 and stat.S_IMODE(st.st_mode) != 0o600:
        fail(f"{label} file must have mode 0600")
    try:
        with open(path, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError):
        fail(f"cannot parse {label} JSON")
    if not isinstance(data, dict):
        fail(f"{label} payload must be a JSON object")
    return data


def require_single_line(value: object, label: str, allow_empty: bool = False) -> str:
    if not isinstance(value, str):
        fail(f"{label} must be a string")
    if not allow_empty and not value:
        fail(f"{label} is required")
    if not SINGLE_LINE_RE.match(value):
        fail(f"{label} must be a single line")
    return value


def parse_smtp_url(raw_url: str) -> tuple[str, str, int, str | None, str | None]:
    parsed = urllib.parse.urlsplit(raw_url)
    scheme = parsed.scheme.lower()
    if scheme not in ("smtps", "smtp"):
        fail("smtp-url must use smtps:// or smtp://...?tls=required")
    if not parsed.hostname:
        fail("smtp-url is missing a hostname")
    if scheme == "smtp":
        query = urllib.parse.parse_qs(parsed.query, keep_blank_values=True)
        if "required" not in query.get("tls", []):
            fail("smtp:// transport must set tls=required")
    try:
        port = parsed.port
    except ValueError:
        fail("smtp-url contains an invalid port")
    if port is None:
        port = 465 if scheme == "smtps" else 587
    username = (
        urllib.parse.unquote(parsed.username) if parsed.username is not None else None
    )
    password = (
        urllib.parse.unquote(parsed.password) if parsed.password is not None else None
    )
    return scheme, parsed.hostname, port, username, password


def build_message(
    mail_from: str, recipient: str, event: dict
) -> email.message.EmailMessage:
    changed = event.get("changed_env_vars")
    if not isinstance(changed, list) or not changed:
        fail("changed_env_vars must be a non-empty list")
    validated_vars: list[str] = []
    for item in changed:
        if not isinstance(item, str) or item not in ALLOWED_ENV_VARS:
            fail("changed_env_vars contains an unexpected variable name")
        if item not in validated_vars:
            validated_vars.append(item)

    source = require_single_line(event.get("source", "cloud-sync"), "source")
    origin = require_single_line(
        event.get("control_origin", ""), "control_origin", allow_empty=True
    )
    release_tag = require_single_line(
        event.get("release_tag", ""), "release_tag", allow_empty=True
    )
    trigger = require_single_line(event.get("trigger", ""), "trigger", allow_empty=True)
    actor = require_single_line(event.get("actor", ""), "actor", allow_empty=True)
    run_url = require_single_line(event.get("run_url", ""), "run_url", allow_empty=True)
    timestamp = require_single_line(
        event.get("timestamp", ""), "timestamp", allow_empty=True
    )
    control_rv = require_single_line(
        event.get("control_secret_rv", ""), "control_secret_rv", allow_empty=True
    )
    hot_s3_rv = require_single_line(
        event.get("hot_s3_secret_rv", ""), "hot_s3_secret_rv", allow_empty=True
    )

    if run_url and not run_url.startswith("https://"):
        fail("run_url must use https://")

    vars_csv = ", ".join(validated_vars)
    subject = f"[LeptosKit Cloud] Production runtime secrets updated ({vars_csv})"

    lines = [
        "LeptosKit Cloud production runtime environment variables were updated from 1Password.",
        "",
        f"Changed env vars:     {vars_csv}",
        f"Source workflow:      {source}",
    ]
    if timestamp:
        lines.append(f"Timestamp (UTC):      {timestamp}")
    if origin:
        lines.append(f"Control origin:       {origin}")
    if release_tag:
        lines.append(f"Release tag:          {release_tag}")
    if trigger:
        lines.append(f"Trigger:              {trigger}")
    if actor:
        lines.append(f"Actor:                {actor}")
    if control_rv:
        lines.append(f"Control Secret RV:    {control_rv}")
    if hot_s3_rv:
        lines.append(f"Hot S3 Secret RV:     {hot_s3_rv}")
    if run_url:
        lines.append(f"Workflow run:         {run_url}")
    lines.extend(
        [
            "",
            "No secret values are included in this message.",
            "If you did not make this change in 1Password vault 'LeptosKit',",
            "inspect the 1Password activity log and rotate the affected credentials immediately.",
        ]
    )

    msg = email.message.EmailMessage()
    msg["From"] = mail_from
    msg["To"] = recipient
    msg["Subject"] = subject
    msg["Auto-Submitted"] = "auto-generated"
    msg.set_content("\n".join(lines) + "\n")
    return msg


def send_tls_email(smtp_url: str, msg: email.message.EmailMessage) -> None:
    scheme, host, port, username, password = parse_smtp_url(smtp_url)
    tls_context = ssl.create_default_context()
    try:
        if scheme == "smtps":
            with smtplib.SMTP_SSL(
                host, port, timeout=15, context=tls_context
            ) as client:
                client.ehlo()
                if username is not None and password is not None:
                    client.login(username, password)
                client.send_message(msg)
        else:
            with smtplib.SMTP(host, port, timeout=15) as client:
                client.ehlo()
                client.starttls(context=tls_context)
                client.ehlo()
                if username is not None and password is not None:
                    client.login(username, password)
                client.send_message(msg)
    except smtplib.SMTPAuthenticationError:
        fail("SMTP server rejected authentication credentials")
    except smtplib.SMTPRecipientsRefused:
        fail("SMTP server refused the alert recipient address")
    except smtplib.SMTPSenderRefused:
        fail("SMTP server refused the configured mail-from sender")
    except ssl.SSLError as exc:
        fail(
            f"TLS handshake failed while connecting to SMTP server ({type(exc).__name__})"
        )
    except (smtplib.SMTPException, OSError) as exc:
        fail(f"failed to deliver alert email ({type(exc).__name__})")


def main(argv: list[str]) -> int:
    if len(argv) not in (3, 4) or (len(argv) == 4 and argv[3] != "--render-only"):
        fail(
            "usage: notify_cloud_secret_change.py <auth-json> <event-json> [--render-only]"
        )

    auth = read_private_json(argv[1], "auth", require_0600=True)
    event = read_private_json(argv[2], "event", require_0600=False)

    smtp_url = require_single_line(auth.get("smtp_url"), "smtp_url")
    mail_from = require_single_line(auth.get("mail_from"), "mail_from")
    recipient = require_single_line(event.get("recipient"), "recipient")
    if not RECIPIENT_RE.match(recipient):
        fail("recipient must be a bare email address")

    # Always validate SMTP transport security even in --render-only mode.
    parse_smtp_url(smtp_url)
    msg = build_message(mail_from, recipient, event)

    if len(argv) == 4 and argv[3] == "--render-only":
        # Safe offline verification mode: prints only non-secret Subject + Body.
        print(f"Subject: {msg['Subject']}")
        print(msg.get_content(), end="")
        return 0

    send_tls_email(smtp_url, msg)
    print("PASS delivered runtime secret change alert via TLS SMTP")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))

#!/usr/bin/env python3
"""Check an exported iOS IPA's Info.plist against tauri.conf.json.

Usage: verify-ios-ipa.py IPA TAURI_CONF EXPECTED_BUILD

The IPA must carry the configured version, the expected build number and every
URL scheme declared under plugins.deep-link.mobile. Those keys are written into
the committed Info.plist by the Tauri CLI and the deep-link plugin's build
script, and nothing else in the build fails when they go missing.
"""

import json
import plistlib
import sys
import zipfile


def main() -> int:
    if len(sys.argv) != 4:
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        return 2
    ipa, conf_path, expected_build = sys.argv[1:]

    with open(conf_path, encoding="utf-8") as f:
        conf = json.load(f)
    expected_version = conf["version"]
    expected_schemes = {
        scheme
        for domain in conf.get("plugins", {}).get("deep-link", {}).get("mobile", [])
        if not domain.get("appLink", False)
        for scheme in domain.get("scheme", [])
        if scheme not in ("http", "https")
    }

    with zipfile.ZipFile(ipa) as z:
        names = [
            n
            for n in z.namelist()
            if n.startswith("Payload/") and n.endswith(".app/Info.plist") and n.count("/") == 2
        ]
        if len(names) != 1:
            print(f"error: expected one app Info.plist in {ipa}, found {names}", file=sys.stderr)
            return 1
        info = plistlib.loads(z.read(names[0]))

    problems = []
    version = info.get("CFBundleShortVersionString")
    if version != expected_version:
        problems.append(f"CFBundleShortVersionString is {version!r}, expected {expected_version!r}")
    build = info.get("CFBundleVersion")
    if build != expected_build:
        problems.append(f"CFBundleVersion is {build!r}, expected {expected_build!r}")
    schemes = {s for t in info.get("CFBundleURLTypes", []) for s in t.get("CFBundleURLSchemes", [])}
    missing = sorted(expected_schemes - schemes)
    if missing:
        problems.append(f"CFBundleURLTypes lacks the deep-link scheme(s) {', '.join(missing)}")

    if problems:
        for p in problems:
            print(f"error: {ipa}: {p}", file=sys.stderr)
        return 1
    print(f"Verified {ipa}: {version} ({build}), URL schemes {', '.join(sorted(schemes)) or 'none'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

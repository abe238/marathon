# Marathon build recipes. `just gate` must pass before any change is verified.

export PATH := env_var("HOME") + "/.cargo/bin:/opt/homebrew/opt/rustup/bin:/opt/homebrew/bin:" + env_var("PATH")

default: gate

# Format, lint, test, and check the rules every change must meet.
gate: fmt-check lint test rules deny

fmt-check:
    cargo fmt --all --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

# `unsafe` only in crates/power, and no stubs or leftover TODOs.
rules:
    #!/usr/bin/env bash
    set -euo pipefail
    bad=0
    for c in crates/*/; do
      case "$c" in crates/power/|crates/sensors/|crates/app/) continue;; esac
      if grep -rnE '\bunsafe\b' "$c" --include='*.rs' | grep -v '^\s*//' | grep -vE '//.*unsafe'; then
        echo "unsafe outside crates/power: $c"; bad=1
      fi
    done
    if grep -rnE '\b(todo|unimplemented)!|\bTODO\b|\bFIXME\b|\bXXX\b' crates --include='*.rs'; then
      echo "stub or TODO found"; bad=1
    fi
    exit $bad

deny:
    cargo deny --log-level error check

# Release build of everything.
build:
    cargo build --release --workspace

version := `sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1`
app := "dist/Marathon.app"

# Assemble and ad-hoc sign dist/Marathon.app (app + CLI in Contents/Helpers).
bundle: build
    #!/usr/bin/env bash
    set -euo pipefail
    rm -rf "{{app}}" dist/AppIcon.iconset
    mkdir -p "{{app}}/Contents/MacOS" "{{app}}/Contents/Helpers" "{{app}}/Contents/Resources" "{{app}}/Contents/Library/LaunchAgents" dist/AppIcon.iconset
    cp target/release/marathon-app "{{app}}/Contents/MacOS/Marathon"
    cp target/release/marathon "{{app}}/Contents/Helpers/marathon"
    sed "s/VERSION/{{version}}/g" packaging/Info.plist > "{{app}}/Contents/Info.plist"
    cp packaging/com.github.abe238.marathon.agent.plist "{{app}}/Contents/Library/LaunchAgents/"
    for s in 16 32 128 256 512; do
      for scale in 1 2; do
        suffix=$([ $scale = 2 ] && echo @2x || true)
        px=$((s * scale))
        rsvg-convert -w $px -h $px packaging/AppIcon.svg -o "dist/AppIcon.iconset/icon_${s}x${s}${suffix}.png"
      done
    done
    iconutil -c icns dist/AppIcon.iconset -o "{{app}}/Contents/Resources/AppIcon.icns"
    codesign --force --sign - "{{app}}/Contents/Helpers/marathon"
    codesign --force --sign - --identifier com.github.abe238.marathon "{{app}}"
    codesign --verify --strict "{{app}}"
    echo "built {{app}} ({{version}})"

# Install to ~/Applications, link the CLI into ~/.local/bin, and (re)start the app.
install: bundle
    #!/usr/bin/env bash
    set -euo pipefail
    # Keep a running session across the reinstall: hand it to a CLI helper,
    # which the new app takes over when it starts.
    resume=()
    if [ -x ~/.local/bin/marathon ]; then
      resume=($(~/.local/bin/marathon status --json | python3 -c '
    import json, sys
    s = json.load(sys.stdin)
    if s["active"]:
        left = s["remaining_secs"]
        print("on", f"{left}s" if left else "forever", *(["-s"] if s["session"]["mode"] == "system" else []))
    ' || true))
    fi
    osascript -e 'quit app id "com.github.abe238.marathon"' 2>/dev/null || true
    pkill -x Marathon 2>/dev/null || true
    if [ ${#resume[@]} -gt 0 ]; then "{{app}}/Contents/Helpers/marathon" "${resume[@]}"; fi
    mkdir -p ~/Applications
    rm -rf ~/Applications/Marathon.app
    cp -R "{{app}}" ~/Applications/Marathon.app
    mkdir -p ~/.local/bin
    ln -sf ~/Applications/Marathon.app/Contents/Helpers/marathon ~/.local/bin/marathon
    open ~/Applications/Marathon.app
    echo "installed ~/Applications/Marathon.app and ~/.local/bin/marathon"

asset := "Marathon-macos-arm64.tar.gz"

# Package dist/Marathon.app, publish a GitHub release, and fill in the Homebrew formula.
# makehybrid + convert need no mounted volume (mounting can be blocked for tools on
# macOS 27), so the window keeps Finder's default layout.
# Build dist/Marathon.dmg: Marathon.app, an Applications link and a first-open note.
dmg: bundle
    #!/usr/bin/env bash
    set -euo pipefail
    stage=dist/dmg-stage
    rm -rf "$stage" dist/Marathon.dmg dist/Marathon-raw.dmg
    mkdir -p "$stage"
    cp -R "{{app}}" "$stage/"
    ln -s /Applications "$stage/Applications"
    cp "packaging/dmg/Read me first.txt" "$stage/"
    hdiutil makehybrid -hfs -hfs-volume-name Marathon -default-volume-name Marathon -o dist/Marathon-raw.dmg "$stage"
    hdiutil convert dist/Marathon-raw.dmg -format UDZO -o dist/Marathon.dmg
    rm -rf "$stage" dist/Marathon-raw.dmg
    shasum -a 256 dist/Marathon.dmg | cut -d' ' -f1 > dist/Marathon.dmg.sha256
    echo "built dist/Marathon.dmg"

release: bundle dmg
    #!/usr/bin/env bash
    set -euo pipefail
    v={{version}}
    COPYFILE_DISABLE=1 tar -C dist -czf "dist/{{asset}}" Marathon.app
    shasum -a 256 "dist/{{asset}}" | cut -d' ' -f1 > "dist/{{asset}}.sha256"
    gh release create "v$v" "dist/{{asset}}" "dist/{{asset}}.sha256" dist/Marathon.dmg dist/Marathon.dmg.sha256 --title "Marathon $v" --generate-notes
    sed -e "s/@VERSION@/$v/g" -e "s/@SHA256@/$(cat dist/{{asset}}.sha256)/g" packaging/homebrew/marathon.rb > dist/marathon.rb
    echo "released v$v; copy dist/marathon.rb to abe238/homebrew-tap Formula/marathon.rb"

# Publish the CLI to crates.io (cargo install marathon-cli), dependencies first.
publish-crates:
    for c in core power sensors engine cli; do cargo publish -p marathon-$c; done

# Publish the npm wrapper (npx marathon-mac) at this version.
publish-npm:
    cd packaging/npm && npm version {{version}} --no-git-tag-version --allow-same-version && npm publish --access public

# Publish the PyPI wrapper (uvx marathon-mac) at this version.
publish-pypi:
    cd packaging/pypi && sed -i '' 's/^version = .*/version = "{{version}}"/' pyproject.toml && rm -rf dist && uvx --from build pyproject-build && uvx twine upload dist/*

# Template for abe238/homebrew-tap, Casks/marathon.rb. The release workflow
# fills in @VERSION@ and @SHA256@. Install with: brew install abe238/tap/marathon
# A cask, not a formula: it needs no Command Line Tools and puts the app in
# Applications. Marathon is not notarized, so the cask clears quarantine to
# spare people the "could not verify" pop-up, as the curl installer does.
cask "marathon" do
  version "@VERSION@"
  sha256 "@SHA256@"

  url "https://github.com/abe238/marathon/releases/download/v#{version}/Marathon-macos-arm64.tar.gz"
  name "Marathon"
  desc "Keeps your Mac awake while AI agents and local models work"
  homepage "https://marathon.abediaz.ai"

  depends_on arch: :arm64
  depends_on macos: ">= :sonoma"

  app "Marathon.app"
  binary "#{appdir}/Marathon.app/Contents/Helpers/marathon"

  postflight do
    system_command "/usr/bin/xattr",
                   args: ["-dr", "com.apple.quarantine", "#{appdir}/Marathon.app"],
                   must_succeed: false
  end

  uninstall quit:      "com.github.abe238.marathon",
            launchctl: "com.github.abe238.marathon.agent"

  zap trash: "~/Library/Application Support/Marathon"
end

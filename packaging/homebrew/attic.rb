class Attic < Formula
  desc "Local AI chat vault: import, search and recall your conversations"
  homepage "https://github.com/sksareen/attic"
  version "VERSION_PLACEHOLDER"
  license "MIT"

  # Apple silicon only: ONNX Runtime has no Intel macOS build.
  on_macos do
    depends_on arch: :arm64
    url "https://github.com/sksareen/attic/releases/download/v#{version}/attic-aarch64-apple-darwin.tar.gz"
    sha256 "SHA256_AARCH64_APPLE_DARWIN"
  end

  on_linux do
    on_arm do
      url "https://github.com/sksareen/attic/releases/download/v#{version}/attic-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "SHA256_AARCH64_UNKNOWN_LINUX_GNU"
    end
    on_intel do
      url "https://github.com/sksareen/attic/releases/download/v#{version}/attic-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "SHA256_X86_64_UNKNOWN_LINUX_GNU"
    end
  end

  def install
    bin.install "attic"
  end

  test do
    assert_match "attic", shell_output("#{bin}/attic --help")
  end
end

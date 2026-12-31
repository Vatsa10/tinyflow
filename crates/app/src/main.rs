//! TinyFlow: hold a key, speak, and the text is typed where the cursor is. A menu bar app for macOS; everything
//! runs on the device.

#[cfg(target_os = "macos")]
mod mac;

fn main() {
    #[cfg(target_os = "macos")]
    mac::run();
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("The TinyFlow app is for macOS. On this system, use tinyflow-cli to run the same engine on WAV files.");
        std::process::exit(1);
    }
}

const path = require("node:path");
const desktop = require("../../../apps/desktop/electron-builder.json");

// Keep Electron's app ID, executable, uninstall key and shortcut names.
// installer.ps1 writes latest.yml for the outer GPUI executable.
// --prepackaged supplies the Rust bundle directly to the existing NSIS target.
module.exports = {
  ...desktop,
  directories: { ...desktop.directories, output: process.env.TAVCODE_PAYLOAD_DIR || "../../native/desktop/target/payload" },
  extraResources: [],
  artifactName: "tavcode-native-win-${arch}-${version}.${ext}",
  nsis: {
    ...desktop.nsis,
    include: path.join(__dirname, "installer.nsh"),
    allowToChangeInstallationDirectory: false,
    allowElevation: false,
    packElevateHelper: false,
    differentialPackage: false,
  },
};

// Exact SHA-256 values for reviewed public binary assets. A pathname alone is
// never sufficient: any metadata, compressed payload or pixel change must fail
// the gate until the complete replacement is reviewed deliberately.
export const reviewedBinaryDigests = new Map([
  ["apps/desktop/src-tauri/icons/128x128.png", "5adcb14df7de3d31553cd8f485011fa58dfcc358aea408666edd1afa8fc95ea6"],
  ["apps/desktop/src-tauri/icons/128x128@2x.png", "470b3d95f0ef52b0d7435aa946d928ede6e08b9008aa206c4ddcb371e3128d49"],
  ["apps/desktop/src-tauri/icons/32x32.png", "900ec0c3279f65be8799679d0392ea8ed01c955f2098f4a75c9700b1e2d15090"],
  ["apps/desktop/src-tauri/icons/64x64.png", "4f6012da39c1e7d7def833bf0c27c269f7b1e18459b44168368be27b9795bd4b"],
  ["apps/desktop/src-tauri/icons/Square107x107Logo.png", "b4e9990dc3451943eb5bbf3242145da985ab7783c77abee716e9598152c56cd0"],
  ["apps/desktop/src-tauri/icons/Square142x142Logo.png", "46952738e34cdb201be1d85a4ae5e7a3f4b64d30d7d1e4903399322c9bf51338"],
  ["apps/desktop/src-tauri/icons/Square150x150Logo.png", "d308e6418ed364564a92b9739d4a4ddc5279cc9ef9108ef2c4eac3a912e69565"],
  ["apps/desktop/src-tauri/icons/Square284x284Logo.png", "5dc10d79a0bc1866d76fd3bf245e2f313d69fffde482c129bfe48b2763c2a70f"],
  ["apps/desktop/src-tauri/icons/Square30x30Logo.png", "ed176cd213baa1321ea3b339819598caba31eb3a8cc06949063451543d84546d"],
  ["apps/desktop/src-tauri/icons/Square310x310Logo.png", "0ac72f822819a32bb8f333034b91fd8292f882f592b54f89a352874c7c0cc69d"],
  ["apps/desktop/src-tauri/icons/Square44x44Logo.png", "b65ee7edf508f47c804b176ba79e27ab8b93975fbdabc6ad9bed09de7898e33e"],
  ["apps/desktop/src-tauri/icons/Square71x71Logo.png", "aefad7bb384542aa93f6b5850126770a02edcfc4127f4e68c0ced63d1f946f72"],
  ["apps/desktop/src-tauri/icons/Square89x89Logo.png", "1541a84b82803b9a276688befa56ed7a239bb862cf0baed958a3e4bf3abb8f7a"],
  ["apps/desktop/src-tauri/icons/StoreLogo.png", "98f55bc7f6d3b4d4b4d835fbfc535db7f3aa5d4ac7bbf9543039c4364e40fbea"],
  ["apps/desktop/src-tauri/icons/icon.icns", "dce1122f99233b1c35b1775f82f03482b33accac3ede7dc290d7cb35190ea8fb"],
  ["apps/desktop/src-tauri/icons/icon.ico", "cc8d027cc0fb9d8b98fc082a9c774b5c8f05093bcd45b0b857208e4ce4d50719"],
  ["apps/desktop/src-tauri/icons/icon.png", "e46476a852a08b07b1364e02123bb39ffddab5bf549d8aa10b765d332abe93ff"],
  ["docs/assets/demo.gif", "09ce4804cef8a2c6ea57518c55c7e1269df15ca2c26412c1717389be6d9499c6"],
  ["docs/assets/screenshot-navigator.jpg", "ca49a1ce126088763dbf9718704a859ee867b606ff6f0a228aa642dd5fd39c79"],
  ["docs/assets/screenshot-review-inbox.jpg", "256d99a38d43a02ff40795b56ae9d5b65aecd666fe328caa15a7783fa0b8fdb8"],
]);

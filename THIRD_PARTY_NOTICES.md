# Third-party notices

Code Hangar's original source is licensed under Apache-2.0. Third-party
components remain under their own licenses and copyright notices.

## Tauri

The desktop application is built with Tauri and Tauri plugins, licensed under
Apache-2.0 OR MIT by their respective contributors.

Repository: <https://github.com/tauri-apps/tauri>

## React and Lucide

The UI uses React/React DOM (MIT) and Lucide React (ISC). Copyright belongs to
their respective contributors.

Repositories: <https://github.com/facebook/react>,
<https://github.com/lucide-icons/lucide>

## SQLite, SQLCipher, OpenSSL and rusqlite

The encrypted list uses rusqlite's bundled SQLCipher build, with OpenSSL built from
source. rusqlite is MIT licensed, OpenSSL 3 is Apache-2.0. SQLite and SQLCipher
remain under their own licenses and notices.

Repositories: <https://github.com/rusqlite/rusqlite>,
<https://github.com/sqlcipher/sqlcipher>, <https://github.com/openssl/openssl>

## Microsoft WebView2 Runtime

Windows installers include the offline Microsoft Edge WebView2 Runtime so
Code Hangar can install without downloading a bootstrapper. The runtime is
Microsoft redistributable material governed by Microsoft's WebView2 terms and
is not covered by Code Hangar's Apache-2.0 license.

Documentation: <https://developer.microsoft.com/microsoft-edge/webview2/>

## Remaining dependencies

The full exact dependency graphs and versions are recorded in `Cargo.lock` and
`package-lock.json`. The license texts of every component inside the programs are in
[`THIRD-PARTY-LICENSES.txt`](apps/desktop/src-tauri/THIRD-PARTY-LICENSES.txt), which both
installers place beside the app. `node scripts/third-party-licenses.mjs` writes it again
after a dependency changes.
See [`SOURCES.md`](SOURCES.md) for the directly incorporated dependency families.

# Webpack 5.114.3

This browser fixture builds a static route chooser from the two files in
`source/`. The entry uses Webpack's automatic public path. Its first click
requests one additional JavaScript file. A second import reuses the module
and the route button becomes a separate action.

To reproduce the output, copy `build.cjs`, `package.json`, `package-lock.json`
and `source/` to a temporary directory. Run these commands there with Node
and npm installed.

```sh
npm ci --ignore-scripts --no-audit --no-fund
node build.cjs
sha256sum bundle/entry.js bundle/ridge.js
```

The pinned dependencies include
[webpack](https://registry.npmjs.org/webpack/-/webpack-5.114.3.tgz)
published under the MIT license. npm checks package integrity using the
lockfile. The build script disables minification and trims trailing whitespace
in the generated files for a stable text diff.

| Fixture | SHA-256 |
|---|---|
| entry.js | `abbed3c45b80234eb26b631ebe9d5fd9fb5a0a725b4794d963dcadb0a8aa5bfc` |
| ridge.js | `e8e591dd762dca10683e1b8a2cc1126dd0eef5d30b86ea3daec4deea89466593` |

The browser integration test and `scripts/qemu-web.py --bundle` consume
the checked-in files directly. Building Orbita OS does not run npm and
does not include these scripts in the operating system image.

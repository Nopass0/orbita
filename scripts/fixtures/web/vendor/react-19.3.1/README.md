# React 19.3.1

The test module wraps the production CommonJS exports from the npm
packages [react](https://registry.npmjs.org/react/-/react-19.3.1.tgz),
[react-dom](https://registry.npmjs.org/react-dom/-/react-dom-19.3.1.tgz)
and [scheduler](https://registry.npmjs.org/scheduler/-/scheduler-0.28.0.tgz)
in an ES module. All three packages use the same MIT license.

Run `python3 rebuild.py` with Node installed to reproduce the module.
The script verifies each npm archive with SHA-512, uses Terser 5.51.4
without compression transformations and checks the final SHA-256.

This fixture exercises the web-facing React renderer, event delegation
and hook updates. The module is never linked into Orbita OS images.

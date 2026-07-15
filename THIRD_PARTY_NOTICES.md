# Third-Party Notices

Judy embeds Janet through the Rust `janetrs` ecosystem. Exact dependency
versions and source checksums are recorded in `Cargo.lock`; `just supply-chain`
checks the locked graph for advisories, disallowed licenses, dependency bans,
and unapproved sources. It validates policy but does not generate this file.

The native runtime stack currently includes these MIT-licensed components:

- Janet 1.37.2 C runtime — copyright Calvin Rose and contributors.
- `evil-janet` 1.37.2 packaging — copyright Andrew Chambers.
- `janetrs` 0.8.0 Rust bindings — copyright Eric Shimizu Karbstein.
- `janetrs_macros` 0.7.3 and `janetrs_version` 0.1.0 — copyright Eric
  Shimizu Karbstein.

No additional Janet native modules are compiled into the current experimental
runtime. The complete Rust dependency graph and its resolved versions remain in
`Cargo.lock`; distributors are responsible for carrying Judy's `LICENSE`, this
notice, and the license material required by the locked dependencies.

The MIT license used by the Janet components above follows:

> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

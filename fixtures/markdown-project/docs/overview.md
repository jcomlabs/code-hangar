# Overview

This project is here to be read. Everything below goes through the same engine
that renders your own files, so what holds here holds there.

<!-- A note to whoever edits this file: the reader hides HTML comments, and the
     **bold** and [link](https://example.invalid/) inside this one are not
     parsed either. If you can read this sentence in the rendered view, that is
     a bug worth reporting. -->

## What the reader will and will not do

| Construct | What happens | Kept local |
| --- | :-- | --: |
| Remote image | blocked, shown as a badge | yes |
| Local image | named, never loaded | yes |
| Script link | kept inert, never clickable | yes |
| Punctuation | left exactly as typed | yes |

## Your text is not rewritten

Run the build with --locked --offline before shipping: two hyphens each, here in
prose, not an em dash. A quotation stays straight: "ship it", and an ellipsis
stays as three dots... exactly as typed. An entity you wrote still resolves:
&copy; 2026.

## Code stays code

```bash
# The markers below stay literal, comment syntax included
npm run build -- --locked
echo "<!-- not a comment in here -->"
```

## Links and images

A link to another page of this project: [the system prompt](../prompts/system.md).
One that must never become clickable: [do not run](javascript:alert(1)).

![Local diagram](./diagram.png)

![Blocked remote image](https://example.invalid/remote.png)

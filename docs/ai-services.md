# AI services in Code Hangar AI Connector

How the AI Connector's own AI features choose a service, what they send and where keys are kept. For the steps, see [Set up Code Hangar's own AI](set-up-code-hangar-ai.md). Code Hangar without the AI Connector has none of this.

Neither edition includes an AI model, and nothing is sent until you set up a service.

| Feature | Services it can use |
|---|---|
| Explain, Review code | General AI |
| Second opinion | Jev or General AI, as you choose |

## General AI

One of three options, each with its own saved settings. You choose which one is in use.

- **A local AI model on your PC**, through the server of a program such as LM Studio or Ollama. Only an address on this PC is accepted.
- **An online AI service**: address, request format, model and your key. Presets fill in the address of some services; they don't imply any agreement with them.
- **ChatGPT through the Codex app**: Code Hangar runs the `codex.exe` you choose and you sign in through Codex itself. Code Hangar never asks for, reads or copies that sign-in. What you send goes to OpenAI.

**Test and save** sends a short fixed message, never project text. Before a request with your text, Code Hangar shows exactly what will be sent and where. Private and protected files, and text that looks like a key or a password, are not sent.

There is no automatic change from one service to another: when a request fails, it says so and stops.

## Jev

Jev is a model made for decisions. It answers one question ("Can this be removed?") with Yes, No or "Check this yourself" and how sure it is. It can run at:

| Where | Address |
|---|---|
| TypeSafe | `https://api.typesafe.ai/v1/systemone` |
| OpenRouter | `https://openrouter.ai/api/alpha/decisions` |
| Another address | A server that speaks the same format; you type its address |

Code Hangar asks for the latest Jev and shows the name of the version that answered. An answer that doesn't have the expected question, labels, scores and model name is rejected.

## Second opinion

It starts from a finished cleanup check. Code Hangar builds the evidence itself: counts, sizes, dates, what links to the files, and what it couldn't check. Keys, full paths and file contents are left out. You see all of it before you send it, and it is built again when the answer arrives: if the files changed meanwhile, the answer isn't used.

The answer is advice. It never selects, approves or blocks a file change, and every delete still needs your confirmation.

The first time you reach a removal, a small card offers a second opinion. **Not now** hides it; **Offer a second opinion again** in Settings brings it back.

## Keys

Keys are stored in Windows Credential Manager, never in Code Hangar's data file. Each service has its own key, and none is used for another: Jev's OpenRouter key is not used by General AI, and the other way round. General AI's key is kept for the address it was saved for. If you change the address, Code Hangar doesn't send the old key there unless you confirm it.

You can also leave a key in Windows Credential Manager for Code Hangar to find, as a generic credential with one of these names:

| Credential name | Used for |
|---|---|
| `code-hangar-import/jev-typesafe` | Jev at TypeSafe |
| `code-hangar-import/jev-openrouter` | Jev at OpenRouter |
| `code-hangar-import/general-ai` | General AI's online service |

Add it by hand in **Credential Manager › Windows Credentials › Add a generic credential**, so the key isn't left in a command history. Code Hangar then asks in **Settings › AI assistance** whether to use it. If you say yes, it copies the key to that service's own place. It never deletes the credential you added: remove it yourself afterwards.

A connected AI app can ask for a key to be set up, but never sees or sends one: Windows' own key window opens, names the app and the service, and you type the key there.

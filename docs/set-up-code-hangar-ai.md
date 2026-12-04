# Set up Code Hangar's own AI

**Code Hangar AI Connector** has its own AI features, and you don't need any other app to use them:

- **Explain** describes a file, or a part of it, in plain words.
- **Review code** lists the risks and possible mistakes worth checking.
- **Second opinion** gives advice before you remove files: Yes, No or "Check this yourself", with how sure it is.

Code Hangar doesn't include an AI model. You choose which one answers, and nothing is sent until you set one up. Everything here is off by default.

## Choose where answers come from

Open **Settings › AI assistance › Set up Explain with AI** and, under **Where answers come from**, choose one:

- **Local AI model on your PC**, such as one in LM Studio or Ollama. Your text never leaves your PC, and there's no cost per use. Start the program first, then press **Find local AI programs on this PC** and **Use** next to the one you want; Code Hangar fills in its address and first model. Code Hangar doesn't install or start the program for you.
- **Online AI service with your API key**, such as OpenAI or OpenRouter. Your key is stored in Windows Credential Manager and is sent only to the address it was saved for.
- **ChatGPT sign-in through the Codex app.** If Codex is installed and you're signed in, Code Hangar can use it, with no API key. Code Hangar never reads or copies your sign-in. What you send goes to OpenAI.

Press **Test and save**. The test sends a tiny message, never your project text. To stop using AI, choose **Off (nothing is sent)** and press **Save**.

You can save more than one option and switch between them later under **Your options**, without typing anything again.

## Before anything is sent

Before each request, **See exactly what will be sent** shows what goes, where it goes and which model answers. Nothing leaves until you press the send button, which names where it goes. Private files, such as `.env`, and anything that looks like a password or key are never sent.

Some buttons are marked **(sends now)**: they send straight away, and the line above them says how much text goes and where.

An answer only explains. It can't edit files, clean up or approve anything.

## Second opinion

Open **Settings › AI assistance › Second opinion**. Under **Who answers?**, choose a default for advice before removing files.

- **Off** keeps Second opinion turned off.
- **Jev** shows **Where Jev runs**. Choose **TypeSafe**, **OpenRouter** or **Another address** and enter the connection details. Each destination keeps its own key.
- **General AI** uses the AI configured in **Set up Explain with AI**.

Press **Save default** to use your choice. When both services are ready, you can pick the other one for an individual request. You see exactly what will be sent and still confirm any file action yourself.

## Keys and what they cost

Each AI has its own key, and keys are never shared between them. An online service may charge for what you send; the usage estimate in Code Hangar is a guide, not a bill. A local AI model on your PC costs nothing per use, but uses your PC's power.

AI apps you connect to Code Hangar never see your keys. To connect one, see [Connect your AI app](connect-your-ai-app.md).

# My device for Runewatt

A [Runewatt](https://github.com/Runewatt/Runewatt) plugin that turns a device on and off over
its local HTTP API. Replace this with what your plugin does and which devices it supports.

## Install

In Runewatt, open **Plugins › Browse**, paste this repository under **Install from GitHub**,
review what it asks for, and install. Then set:

| Setting | What to type |
| --- | --- |
| Device address | The device's IP address on your network, like `192.168.1.40` |
| Name | What to call it |
| Check every | How often to read its state, in seconds |

## Make it yours

This repository started from Runewatt's plugin template. `AGENTS.md` walks you (or your AI
coding assistant) through finding out what your device speaks and turning that into a plugin.
Releases are built by `.github/workflows/release.yml` when you push a tag like `v0.1.0`.

## License

MIT-0

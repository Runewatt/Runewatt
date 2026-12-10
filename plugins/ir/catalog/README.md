# IR remote catalog

`flipper-irdb.txt` holds the protocol-coded commands of about 1,400 remotes from
[Flipper-IRDB](https://github.com/Lucaslhm/Flipper-IRDB), which its contributors dedicate to
the public domain under CC0 1.0. Raw timing captures are left out.

Rebuild it from a checkout with `python3 scripts/ir-catalog.py <path to Flipper-IRDB>`; the
first line records the commit it was made from.

## Air conditioners

`smartir-climate.txt` lists the air conditioner code files of
[SmartIR](https://github.com/smartHomeHub/SmartIR) that the plugin can send (Broadlink and
ESPHome ones): file number, controller, manufacturer and models. The codes aren't built in; the
plugin fetches a file from the commit on the first line when you try or add that air
conditioner. Rebuild the list from a checkout with `python3 scripts/ir-climate.py <path to SmartIR>`.

SmartIR is under the MIT license:

```text
MIT License

Copyright (c) 2019 Vassilis Panos

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

// Gathers the microphone into frames off the main thread (listen.ts). A file of its own, served
// from Runewatt like any script: the page's security policy loads worklets from nowhere else.
class Chunker extends AudioWorkletProcessor {
  constructor(options) {
    super()
    this.size = options.processorOptions.frame
    this.buf = new Float32Array(this.size)
    this.n = 0
  }
  process(inputs) {
    const ch = inputs[0] && inputs[0][0]
    if (ch)
      for (let i = 0; i < ch.length; i++) {
        this.buf[this.n++] = ch[i]
        if (this.n === this.size) {
          this.port.postMessage(this.buf)
          this.buf = new Float32Array(this.size)
          this.n = 0
        }
      }
    return true
  }
}
registerProcessor('runewatt-chunker', Chunker)

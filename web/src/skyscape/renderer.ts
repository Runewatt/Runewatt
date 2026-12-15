// Draws the skyscape with WebGPU (shaders.ts explains the passes). Owns the device, the targets
// and the pipelines; told what to draw each frame by the driver (driver.ts).
import { BUFFER, STAGE, TEXTURE, webgpu, type GpuBindGroup, type GpuBuffer, type GpuCanvasContext, type GpuDevice, type GpuLayout, type GpuPipeline, type GpuSampler, type GpuTexture } from './gpu'
import { FINAL_WGSL, LUT_WGSL, SCENE_WGSL, UI_WGSL } from './shaders'
import { MAX_PANELS, PANEL_FLOATS } from './panels'
import { SKYLINE_FLOATS } from './skyline'

/** The uniform block, in vec4s (`struct U` in shaders.ts). */
export const UNIFORM_VEC4S = 21
const LUT_W = 192
const LUT_H = 108
const HDR = 'rgba16float'

export interface Frame {
  /** The uniform block, packed (packUniforms in driver.ts). */
  uniforms: Float32Array
  panels: Float32Array
  panelCount: number
  /** Redraw the clear-sky table (the sun or moon moved). */
  lut: boolean
  /** Redraw the half-resolution scene (else the last one is reused). */
  scene: boolean
  /** Draw water and snow on panels. */
  edges: boolean
}

/** A tiling field of random values: sampled with linear filtering it's smooth value noise. */
function noiseTexels(size: number): Uint8Array {
  const out = new Uint8Array(size * size * 4)
  let s = 0x2f6e2b1
  for (let i = 0; i < out.length; i++) {
    s ^= s << 13
    s ^= s >>> 17
    s ^= s << 5
    out[i] = s & 255
  }
  return out
}

export class SkyRenderer {
  /** Whether the canvas shows brighter-than-white (an HDR display and a browser that allows it). */
  readonly hdr: boolean
  private device: GpuDevice
  private context: GpuCanvasContext
  private uniforms: GpuBuffer
  private panelBuf: GpuBuffer
  private landBuf: GpuBuffer
  private repeat: GpuSampler
  private clampS: GpuSampler
  private noise: GpuTexture
  private lutTex: GpuTexture
  private sceneTex: GpuTexture | null = null
  private uiTex: GpuTexture | null = null
  private g0: GpuBindGroup
  private sceneGroup: GpuBindGroup
  private finalGroup: GpuBindGroup | null = null
  private finalLayout: GpuLayout
  private pipes: { lut: GpuPipeline; scene: GpuPipeline; ui: GpuPipeline; final: GpuPipeline; edge: GpuPipeline }
  private width = 0
  private height = 0
  private lost = false

  /** WebGPU on `canvas`, or null where there's none (or it fails to start). */
  static async create(canvas: HTMLCanvasElement, wantHdr: boolean): Promise<SkyRenderer | null> {
    const gpu = webgpu()
    if (!gpu) return null
    try {
      const adapter = await gpu.requestAdapter({ powerPreference: 'low-power' })
      if (!adapter) return null
      const device = await adapter.requestDevice()
      const context = canvas.getContext('webgpu') as unknown as GpuCanvasContext | null
      if (!context) {
        device.destroy()
        return null
      }
      let hdr = false
      let format = gpu.getPreferredCanvasFormat()
      if (wantHdr) {
        try {
          context.configure({ device, format: HDR, alphaMode: 'opaque', toneMapping: { mode: 'extended' } })
          hdr = true
          format = HDR
        } catch {
          hdr = false
        }
      }
      if (!hdr) context.configure({ device, format, alphaMode: 'opaque' })
      return new SkyRenderer(device, context, format, hdr)
    } catch {
      return null
    }
  }

  private constructor(device: GpuDevice, context: GpuCanvasContext, format: string, hdr: boolean) {
    this.device = device
    this.context = context
    this.hdr = hdr
    void device.lost.then(() => (this.lost = true))
    const d = device
    this.uniforms = d.createBuffer({ size: UNIFORM_VEC4S * 16, usage: BUFFER.UNIFORM | BUFFER.COPY_DST })
    this.panelBuf = d.createBuffer({ size: MAX_PANELS * PANEL_FLOATS * 4, usage: BUFFER.STORAGE | BUFFER.COPY_DST })
    this.landBuf = d.createBuffer({ size: SKYLINE_FLOATS * 4, usage: BUFFER.STORAGE | BUFFER.COPY_DST })
    this.repeat = d.createSampler({ magFilter: 'linear', minFilter: 'linear', addressModeU: 'repeat', addressModeV: 'repeat' })
    this.clampS = d.createSampler({ magFilter: 'linear', minFilter: 'linear', addressModeU: 'clamp-to-edge', addressModeV: 'clamp-to-edge' })
    this.noise = d.createTexture({ size: [256, 256], format: 'rgba8unorm', usage: TEXTURE.TEXTURE_BINDING | TEXTURE.COPY_DST })
    d.queue.writeTexture({ texture: this.noise }, noiseTexels(256), { bytesPerRow: 256 * 4 }, [256, 256])
    this.lutTex = d.createTexture({ size: [LUT_W, LUT_H], format: HDR, usage: TEXTURE.TEXTURE_BINDING | TEXTURE.RENDER_ATTACHMENT })

    const both = STAGE.VERTEX | STAGE.FRAGMENT
    const g0Layout = d.createBindGroupLayout({
      entries: [
        { binding: 0, visibility: both, buffer: { type: 'uniform' } },
        { binding: 1, visibility: both, buffer: { type: 'read-only-storage' } },
      ],
    })
    const tex = (binding: number) => ({ binding, visibility: STAGE.FRAGMENT, texture: { sampleType: 'float' } })
    const samp = (binding: number) => ({ binding, visibility: STAGE.FRAGMENT, sampler: { type: 'filtering' } })
    const sceneLayout = d.createBindGroupLayout({ entries: [tex(0), samp(1), tex(2), { binding: 3, visibility: STAGE.FRAGMENT, buffer: { type: 'read-only-storage' } }] })
    this.finalLayout = d.createBindGroupLayout({ entries: [tex(0), samp(1), tex(2), tex(3), tex(4), samp(5)] })
    this.g0 = d.createBindGroup({ layout: g0Layout, entries: [{ binding: 0, resource: { buffer: this.uniforms } }, { binding: 1, resource: { buffer: this.panelBuf } }] })
    this.sceneGroup = d.createBindGroup({
      layout: sceneLayout,
      entries: [{ binding: 0, resource: this.lutTex.createView() }, { binding: 1, resource: this.repeat }, { binding: 2, resource: this.noise.createView() }, { binding: 3, resource: { buffer: this.landBuf } }],
    })

    const pipe = (code: string, vs: string, fs: string, layouts: GpuLayout[], format: string, blend?: object) => {
      const module = d.createShaderModule({ code })
      if (import.meta.env.DEV) {
        void module.getCompilationInfo?.().then((info) => {
          for (const m of info.messages) if (m.type === 'error') console.error(`skyscape ${fs}: ${m.lineNum}: ${m.message}`)
        })
      }
      return d.createRenderPipeline({
        layout: d.createPipelineLayout({ bindGroupLayouts: layouts }),
        vertex: { module, entryPoint: vs },
        fragment: { module, entryPoint: fs, targets: [{ format, ...(blend ? { blend } : {}) }] },
        primitive: { topology: 'triangle-list' },
      })
    }
    const max = { color: { operation: 'max', srcFactor: 'one', dstFactor: 'one' }, alpha: { operation: 'max', srcFactor: 'one', dstFactor: 'one' } }
    const over = { color: { operation: 'add', srcFactor: 'one', dstFactor: 'one-minus-src-alpha' }, alpha: { operation: 'add', srcFactor: 'one', dstFactor: 'one-minus-src-alpha' } }
    this.pipes = {
      lut: pipe(LUT_WGSL, 'vsFull', 'fsLut', [g0Layout], HDR),
      scene: pipe(SCENE_WGSL, 'vsFull', 'fsScene', [g0Layout, sceneLayout], HDR),
      ui: pipe(UI_WGSL, 'vsUi', 'fsUi', [g0Layout], 'rgba8unorm', max),
      final: pipe(FINAL_WGSL, 'vsFull', 'fsFinal', [g0Layout, this.finalLayout], format),
      edge: pipe(FINAL_WGSL, 'vsEdge', 'fsEdge', [g0Layout, this.finalLayout], format, over),
    }
  }

  get ok() {
    return !this.lost
  }

  /** Size the drawing to `width` x `height` device pixels (the canvas is set to match). */
  resize(width: number, height: number) {
    if (width === this.width && height === this.height) return
    this.width = width
    this.height = height
    this.sceneTex?.destroy()
    this.uiTex?.destroy()
    const hw = Math.max(1, Math.ceil(width / 2))
    const hh = Math.max(1, Math.ceil(height / 2))
    this.sceneTex = this.device.createTexture({ size: [hw, hh], format: HDR, usage: TEXTURE.TEXTURE_BINDING | TEXTURE.RENDER_ATTACHMENT })
    this.uiTex = this.device.createTexture({ size: [hw, hh], format: 'rgba8unorm', usage: TEXTURE.TEXTURE_BINDING | TEXTURE.RENDER_ATTACHMENT })
    this.finalGroup = this.device.createBindGroup({
      layout: this.finalLayout,
      entries: [
        { binding: 0, resource: this.sceneTex.createView() },
        { binding: 1, resource: this.repeat },
        { binding: 2, resource: this.noise.createView() },
        { binding: 3, resource: this.lutTex.createView() },
        { binding: 4, resource: this.uiTex.createView() },
        { binding: 5, resource: this.clampS },
      ],
    })
  }

  /** The land around the home, [`SKYLINE_FLOATS`] heights in degrees. */
  setSkyline(heights: Float32Array) {
    if (!this.lost && heights.length === SKYLINE_FLOATS) this.device.queue.writeBuffer(this.landBuf, 0, heights)
  }

  render(f: Frame) {
    if (this.lost || !this.sceneTex || !this.uiTex || !this.finalGroup) return
    const d = this.device
    d.queue.writeBuffer(this.uniforms, 0, f.uniforms)
    if (f.panelCount > 0) d.queue.writeBuffer(this.panelBuf, 0, f.panels, 0, f.panelCount * PANEL_FLOATS)
    const enc = d.createCommandEncoder()
    const pass = (view: object, load: 'clear' | 'load' = 'clear') =>
      enc.beginRenderPass({ colorAttachments: [{ view, loadOp: load, storeOp: 'store', clearValue: { r: 0, g: 0, b: 0, a: 0 } }] })
    if (f.lut) {
      const p = pass(this.lutTex.createView())
      p.setPipeline(this.pipes.lut)
      p.setBindGroup(0, this.g0)
      p.draw(3)
      p.end()
    }
    if (f.scene) {
      const p = pass(this.sceneTex.createView())
      p.setPipeline(this.pipes.scene)
      p.setBindGroup(0, this.g0)
      p.setBindGroup(1, this.sceneGroup)
      p.draw(3)
      p.end()
    }
    // Panels move with every scroll: their shadows are redrawn each frame (it's cheap).
    const q = pass(this.uiTex.createView())
    if (f.panelCount > 0) {
      q.setPipeline(this.pipes.ui)
      q.setBindGroup(0, this.g0)
      q.draw(6, f.panelCount)
    }
    q.end()
    const out = pass(this.context.getCurrentTexture().createView())
    out.setPipeline(this.pipes.final)
    out.setBindGroup(0, this.g0)
    out.setBindGroup(1, this.finalGroup)
    out.draw(3)
    if (f.edges && f.panelCount > 0) {
      out.setPipeline(this.pipes.edge)
      out.draw(6, f.panelCount * 3)
    }
    out.end()
    d.queue.submit([enc.finish()])
  }

  destroy() {
    try {
      this.context.unconfigure()
    } catch {
      // Already gone with the device.
    }
    this.device.destroy()
  }
}

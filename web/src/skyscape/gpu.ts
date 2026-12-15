// The slice of WebGPU the skyscape uses, typed by hand: TypeScript's DOM library doesn't carry
// WebGPU yet, and this is all we need. Flags are the spec's numbers (the GPU* globals exist only
// where WebGPU does).

export const BUFFER = { COPY_DST: 0x8, UNIFORM: 0x40, STORAGE: 0x80 } as const
export const TEXTURE = { COPY_DST: 0x2, TEXTURE_BINDING: 0x4, RENDER_ATTACHMENT: 0x10 } as const
export const STAGE = { VERTEX: 0x1, FRAGMENT: 0x2 } as const

export interface Gpu {
  requestAdapter(o?: { powerPreference?: 'low-power' | 'high-performance' }): Promise<GpuAdapter | null>
  getPreferredCanvasFormat(): string
}
export interface GpuAdapter {
  requestDevice(o?: object): Promise<GpuDevice>
}
export interface GpuObject {
  label?: string
}
export type GpuBuffer = GpuObject & { destroy(): void }
export type GpuTexture = GpuObject & { createView(): GpuView; destroy(): void; width: number; height: number }
export type GpuView = GpuObject
export type GpuSampler = GpuObject
export type GpuLayout = GpuObject
export type GpuBindGroup = GpuObject
export type GpuPipeline = GpuObject
export interface GpuModule extends GpuObject {
  getCompilationInfo?(): Promise<{ messages: { type: string; message: string; lineNum: number }[] }>
}
export interface GpuPass {
  setPipeline(p: GpuPipeline): void
  setBindGroup(i: number, g: GpuBindGroup): void
  draw(vertices: number, instances?: number): void
  end(): void
}
export interface GpuEncoder {
  beginRenderPass(o: object): GpuPass
  finish(): object
}
export interface GpuDevice {
  createShaderModule(o: { code: string; label?: string }): GpuModule
  createRenderPipeline(o: object): GpuPipeline
  createBindGroupLayout(o: object): GpuLayout
  createPipelineLayout(o: { bindGroupLayouts: GpuLayout[] }): GpuLayout
  createBindGroup(o: object): GpuBindGroup
  createBuffer(o: { size: number; usage: number; label?: string }): GpuBuffer
  createTexture(o: object): GpuTexture
  createSampler(o: object): GpuSampler
  createCommandEncoder(): GpuEncoder
  queue: {
    writeBuffer(b: GpuBuffer, offset: number, data: ArrayBufferView, dataOffset?: number, size?: number): void
    writeTexture(dst: object, data: ArrayBufferView, layout: object, size: number[]): void
    submit(cmds: object[]): void
  }
  lost: Promise<{ reason: string; message: string }>
  destroy(): void
}
export interface GpuCanvasContext {
  configure(o: object): void
  unconfigure(): void
  getCurrentTexture(): GpuTexture
}

/** The browser's WebGPU, if it has one. */
export const webgpu = (): Gpu | null => (typeof navigator !== 'undefined' && (navigator as Navigator & { gpu?: Gpu }).gpu) || null

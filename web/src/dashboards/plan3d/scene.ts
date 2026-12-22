// Draws the 3D floor plan with three.js, loaded only when a plan is shown in 3D (Plan3d.vue imports
// this file on demand). Three things keep it light enough for a phone or a wall panel:
//
// - Everything that stays put is merged into one mesh per material, so a furnished floor is some
//   dozens of draws.
// - Lamps aren't three.js lights. Each room's materials are told only that room's brightest lamps,
//   so light never comes through a wall and no lamp needs a shadow map. The sun (or moon) is the one
//   real light, and its shadows are drawn again only when it or a door moves.
// - Nothing is drawn unless something changed. A still house costs nothing.
import {
  ACESFilmicToneMapping,
  AdditiveBlending,
  BoxGeometry,
  BufferAttribute,
  BufferGeometry,
  CanvasTexture,
  Color,
  CylinderGeometry,
  DirectionalLight,
  Group,
  HemisphereLight,
  IcosahedronGeometry,
  Mesh,
  MeshBasicMaterial,
  MeshLambertMaterial,
  PCFShadowMap,
  PerspectiveCamera,
  PlaneGeometry,
  RepeatWrapping,
  SRGBColorSpace,
  Scene,
  Shape,
  ShapeGeometry,
  Sprite,
  SpriteMaterial,
  Vector2,
  Vector3,
  Vector4,
  WebGLRenderer,
  type Material,
  type Texture,
} from 'three'
import { RoundedBoxGeometry } from 'three/addons/geometries/RoundedBoxGeometry.js'
import { mergeGeometries } from 'three/addons/utils/BufferGeometryUtils.js'
import { loadIconSet, resolveIcon } from '@/icons/catalog'
import type { AppLook } from './apps'
import { leavesOf, type Leaf } from './elements'
import { shapesOf } from './decor'
import { KIT, type Part } from './furniture'
import { WALL_H, inside, type P2 } from './geometry'
import type { Body, HousePlan, HouseState, RGB, V3 } from './plan'
import { HOME, eased, near, type View } from './view'

/** Lamps one room's materials can be told about; past these, its dimmest go without. */
const SLOTS = 6
const FOV = 32
const OUT = 'out'
/** Frames in a row to judge a screen by, and what's too slow (milliseconds a frame). */
const JUDGE = 24
const SLOW_MS = 55

interface Zone {
  p: { value: Vector3[] }
  c: { value: Vector4[] }
}
interface Lamp {
  index: number
  zone: string
  at: Vector3
  power: number
  /** How fast it falls off: a ceiling light reaches further than one on a table. */
  falloff: number
  shade: MeshBasicMaterial
  halo: SpriteMaterial
  /** What its shade looks like with the light off. */
  off: Color
  color: Color
  level: number
}
type Put = (g: BufferGeometry, m: Material) => void
type BodyOf<K extends string> = Extract<Body, { kind: K }>
type OpeningLook = HousePlan['openings'][number]

const lerp = (a: number, b: number, k: number) => a + (b - a) * k
const smooth = (x: number, a: number, b: number) => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)))
  return t * t * (3 - 2 * t)
}
/** A color part of the way along a list of stops. */
function along(stops: [number, string][], t: number): Color {
  const i = stops.findIndex(([at]) => t <= at)
  if (i === 0) return new Color(stops[0]![1])
  if (i < 0) return new Color(stops[stops.length - 1]![1])
  const [[t0, c0], [t1, c1]] = [stops[i - 1]!, stops[i]!]
  return new Color(c0).lerp(new Color(c1), (t - t0) / (t1 - t0))
}
const srgb = ([r, g, b]: RGB) => new Color().setRGB(r / 255, g / 255, b / 255, SRGBColorSpace)

export interface SceneEvents {
  /** After each frame: where a point in the house is on the canvas, from 0 to 1. */
  drawn(place: (p: V3) => [number, number]): void
  /** The screen can't keep up, or the browser took the drawing away. */
  failed(why: 'slow' | 'lost'): void
}

export class HouseScene {
  private renderer: WebGLRenderer
  private scene = new Scene()
  private camera = new PerspectiveCamera(FOV, 1, 0.3, 400)
  private sun = new DirectionalLight('#fff', 3)
  private sky = new HemisphereLight('#fff', '#667', 1)
  private house = new Group()
  private zones = new Map<string, Zone>()
  private materials = new Map<string, MeshLambertMaterial>()
  private owned: { dispose(): void }[] = []
  private textures = new Map<string, Texture>()
  private lamps: Lamp[] = []
  private screens = new Map<number, { material: MeshBasicMaterial; lamp: Lamp; shown: string; on: number }>()
  private doors = new Map<number, { leaves: Group[]; place: (open: number) => Leaf[]; at: number; idle: number }>()
  private shades = new Map<number, { parts: { mesh: Mesh; across: boolean }[]; own: boolean; at: number }>()
  private robots = new Map<number, MeshBasicMaterial>()
  private tints = new Map<string, MeshBasicMaterial>()
  private plan: HousePlan | null = null
  private state: HouseState | null = null
  private view: View = { ...HOME, zoom: 1, x: 0, z: 0 }
  private goal: View | null = null
  private fit = 20
  private frame = 0
  private last = 0
  private slow = 0
  private judged = 0
  private lite = false
  private dead = false
  private size: [number, number] = [0, 0]

  constructor(
    private canvas: HTMLCanvasElement,
    private on: SceneEvents,
    private still: boolean,
  ) {
    this.renderer = new WebGLRenderer({ canvas, antialias: true, alpha: true, powerPreference: 'low-power' })
    this.renderer.toneMapping = ACESFilmicToneMapping
    this.renderer.shadowMap.enabled = true
    this.renderer.shadowMap.type = PCFShadowMap
    this.renderer.shadowMap.autoUpdate = false
    this.sun.castShadow = true
    this.sun.shadow.mapSize.set(2048, 2048)
    this.sun.shadow.bias = -0.0006
    this.sun.shadow.normalBias = 0.03
    this.scene.add(this.sun, this.sun.target, this.sky, this.house)
    canvas.addEventListener('webglcontextlost', this.lost)
  }

  private lost = (e: Event) => {
    e.preventDefault()
    if (!this.dead) this.on.failed('lost')
  }

  dispose() {
    this.dead = true
    cancelAnimationFrame(this.frame)
    this.canvas.removeEventListener('webglcontextlost', this.lost)
    this.clear()
    for (const t of this.textures.values()) t.dispose()
    this.sun.shadow.map?.dispose()
    this.renderer.dispose()
  }

  // ---- what stays put ----

  private clear() {
    for (const o of this.owned) o.dispose()
    this.owned = []
    this.house.clear()
    this.zones.clear()
    this.materials.clear()
    this.lamps = []
    for (const m of [this.screens, this.doors, this.shades, this.robots, this.tints]) m.clear()
  }

  private keep<T extends { dispose(): void }>(x: T): T {
    this.owned.push(x)
    return x
  }

  private zone(id: string): Zone {
    let z = this.zones.get(id)
    if (!z) {
      z = { p: { value: Array.from({ length: SLOTS }, () => new Vector3()) }, c: { value: Array.from({ length: SLOTS }, () => new Vector4(0, 0, 0, 1)) } }
      this.zones.set(id, z)
    }
    return z
  }

  /** Paint for something in a room, lit by the sky, the sun and that room's lamps. */
  private paint(room: string | null, color: string, map?: Texture): MeshLambertMaterial {
    const id = room ?? OUT
    const key = `${id} ${color} ${map?.uuid ?? ''}`
    const had = this.materials.get(key)
    if (had) return had
    const m = this.keep(new MeshLambertMaterial({ color, map: map ?? null }))
    const z = this.zone(id)
    m.onBeforeCompile = (s) => {
      s.uniforms.lampP = z.p
      s.uniforms.lampC = z.c
      s.vertexShader = s.vertexShader
        .replace('#include <common>', '#include <common>\nvarying vec3 vLampP; varying vec3 vLampN;')
        .replace('#include <project_vertex>', '#include <project_vertex>\nvLampP = (modelMatrix * vec4(transformed, 1.0)).xyz; vLampN = mat3(modelMatrix) * normal;')
      s.fragmentShader = s.fragmentShader
        .replace('#include <common>', `#include <common>\nvarying vec3 vLampP; varying vec3 vLampN; uniform vec3 lampP[${SLOTS}]; uniform vec4 lampC[${SLOTS}];`)
        .replace(
          '#include <opaque_fragment>',
          `vec3 lampN = normalize(vLampN);
          for (int i = 0; i < ${SLOTS}; i++) {
            vec3 d = lampP[i] - vLampP;
            float r2 = dot(d, d);
            float facing = max(dot(lampN, d / sqrt(r2 + 0.01)) * 0.7 + 0.3, 0.0);
            outgoingLight += diffuseColor.rgb * lampC[i].rgb * facing / (1.0 + lampC[i].a * r2);
          }
          #include <opaque_fragment>`,
        )
    }
    m.customProgramCacheKey = () => 'plan3d-lamps'
    this.materials.set(key, m)
    return m
  }

  setPlan(plan: HousePlan) {
    this.clear()
    this.plan = plan
    const batches = new Map<Material, BufferGeometry[]>()
    const put = (g: BufferGeometry, m: Material) => {
      const flat = g.index ? g.toNonIndexed() : g
      if (flat !== g) g.dispose()
      const list = batches.get(m)
      if (list) list.push(flat)
      else batches.set(m, [flat])
    }

    // The ground it stands on.
    put(box([plan.mid[0], -0.22, plan.mid[1]], [plan.w + 1.1, 0.2, plan.d + 1.1], 0.09), this.paint(null, '#98948b'))

    for (const r of plan.rooms) {
      const g = new ShapeGeometry(new Shape(r.pts.map(([x, z]) => new Vector2(x, -z))))
      g.rotateX(-Math.PI / 2)
      const uv = g.attributes.uv as BufferAttribute
      for (let i = 0; i < uv.count; i++) uv.setXY(i, uv.getX(i) * 0.5, uv.getY(i) * 0.5)
      const tint = this.keep(new MeshBasicMaterial({ transparent: true, opacity: 0, depthWrite: false }))
      const over = new Mesh(this.keep(g.clone()), tint)
      over.position.y = 0.03
      over.visible = false
      this.house.add(over)
      this.tints.set(r.id, tint)
      const [color, map] = this.floor(r.material)
      put(g, this.paint(r.id, r.floor ?? color, map))
    }
    const walls = new Map(plan.rooms.map((r) => [r.id, r.wall ?? '#dcd4c8']))
    for (const w of plan.walls) put(prism(w.base, w.y0, w.y1), this.paint(w.room, w.room === null ? '#ece6db' : walls.get(w.room)!))

    const blobs: BufferGeometry[] = []
    for (const f of plan.furniture) {
      const turn = (-f.turn * Math.PI) / 180
      const stand = (g: BufferGeometry, color: string) => put(g.rotateY(turn).translate(f.at[0], 0.005 + f.lift, f.at[1]), this.paint(f.room, color))
      if (f.piece.model) shapesOf(f).forEach((at, i) => stand(faceted(at), f.colors[i]!))
      else {
        const { w, h, d, colors } = f.piece
        for (const part of KIT[f.kind] ?? []) stand(solid(part).scale(f.size[0] / w, f.size[1] / h, f.size[2] / d), f.colors[colors.indexOf(part.c)] ?? part.c)
      }
      // Its shadow on the floor, unless it lies flat or hangs.
      if (f.size[1] < 0.05 || f.lift > 0.15) continue
      const g = new PlaneGeometry(f.size[0] + 0.5, f.size[2] + 0.5)
      g.rotateX(-Math.PI / 2)
      g.rotateY(turn)
      g.translate(f.at[0], 0.034, f.at[1])
      blobs.push(g)
    }

    const glass = this.keep(new MeshLambertMaterial({ color: '#a9cbe0', transparent: true, opacity: 0.22, depthWrite: false }))
    plan.openings.forEach((o, i) => {
      const holder = new Group()
      holder.position.set(o.at[0], 0, o.at[1])
      holder.rotation.y = -Math.atan2(o.dir[1], o.dir[0])
      this.house.add(holder)
      if (o.kind === 'window') this.addWindow(i, o, holder, put, glass)
      else if (o.kind === 'door') this.addDoor(i, o, holder, put, glass)
    })

    plan.devices.forEach((d, i) => {
      const b = d.body
      if (b?.kind === 'lamp') this.addLamp(i, b, put)
      else if (b?.kind === 'tv') this.addScreen(i, b, put)
      else if (b?.kind === 'speaker') this.addSpeaker(b, put)
      else if (b?.kind === 'robot') {
        const k = b.v.size as number
        put(new CylinderGeometry(0.18 * k, 0.18 * k, 0.085, 28).translate(b.at[0], 0.06, b.at[2]), this.paint(b.room, b.v.color as string))
        const eye = this.keep(new MeshBasicMaterial({ color: '#59626b' }))
        put(new CylinderGeometry(0.045 * k, 0.045 * k, 0.02, 20).translate(b.at[0], 0.112, b.at[2]), eye)
        this.robots.set(i, eye)
      }
    })

    for (const [m, list] of batches) {
      const merged = this.keep(mergeGeometries(list))
      for (const g of list) g.dispose()
      const mesh = new Mesh(merged, m)
      mesh.castShadow = mesh.receiveShadow = m instanceof MeshLambertMaterial && !m.transparent
      this.house.add(mesh)
    }
    if (blobs.length) {
      const m = this.keep(new MeshBasicMaterial({ color: '#000', map: this.soft(), transparent: true, opacity: 0.34, depthWrite: false }))
      this.house.add(new Mesh(this.keep(mergeGeometries(blobs)), m))
      for (const g of blobs) g.dispose()
    }

    const reach = Math.hypot(plan.w, plan.d) / 2 + 1.5
    const cam = this.sun.shadow.camera
    Object.assign(cam, { left: -reach, right: reach, top: reach, bottom: -reach, near: 1, far: reach * 6 })
    cam.updateProjectionMatrix()
    this.sun.target.position.set(plan.mid[0], 0, plan.mid[1])
    this.view = { ...this.view, x: plan.mid[0], z: plan.mid[1] }
    this.goal = null
    this.measure()
    if (this.state) this.setState(this.state, true)
    this.wake()
  }

  /** A soft glow at a spot; `like` shares another's look. */
  private halo(at: Vector3, size: number, like: SpriteMaterial | null = null): SpriteMaterial {
    const m = like ?? this.keep(new SpriteMaterial({ map: this.soft(), transparent: true, blending: AdditiveBlending, depthWrite: false, opacity: 0 }))
    const s = new Sprite(m)
    s.position.copy(at)
    s.scale.setScalar(size)
    this.house.add(s)
    return m
  }

  // ---- one model for each kind of thing, shaped by its settings ----

  /** A frame of rails round w by h (its bottom middle at 0, 0), with `cols` by `rows` panes in it. */
  private rails(w: number, h: number, thick: number, deep: number, cols: number, rows: number, bar: number): BufferGeometry[] {
    const out = [
      box([0, 0, 0], [w, thick, deep]),
      box([0, h - thick, 0], [w, thick, deep]),
      box([-(w - thick) / 2, 0, 0], [thick, h, deep]),
      box([(w - thick) / 2, 0, 0], [thick, h, deep]),
    ]
    for (let c = 1; c < cols; c++) out.push(box([-w / 2 + (w * c) / cols, 0, 0], [bar, h, deep * 0.8]))
    for (let r = 1; r < rows; r++) out.push(box([0, (h * r) / rows - bar / 2, 0], [w, bar, deep * 0.8]))
    return out
  }

  private addWindow(i: number, o: OpeningLook, holder: Group, put: Put, glass: Material) {
    const { v, width } = o
    const sill = v.sill as number
    const h = WALL_H - sill
    const n = v.panels as number
    const set = (g: BufferGeometry) => g.applyMatrix4(holder.matrixWorld)
    holder.updateMatrixWorld()
    const frame = this.paint(o.room, v.frame as string)
    const pw = width / n
    for (let k = 0; k < n; k++) {
      const x = -width / 2 + pw * (k + 0.5)
      const panes = v.look === 'grid' ? Math.max(1, Math.round(pw / 0.4)) : 1
      for (const g of this.rails(pw, h, 0.045, 0.07, panes, v.look === 'grid' ? Math.max(1, Math.round(h / 0.4)) : 1, 0.02)) put(set(g.translate(x, sill, 0)), frame)
    }
    put(set(box([0, sill, 0], [width, h, 0.015])), glass)
    if (sill > 0.05) put(set(box([0, sill - 0.01, 0.03], [width + 0.06, 0.03, 0.22])), frame)

    // Its shade, on the room's side: drawn when it has one of its own, or a device that moves it.
    const kind = v.shade === 'none' ? 'roller' : v.shade
    const cloth = this.paint(o.room, v.color as string)
    const parts: { mesh: Mesh; across: boolean }[] = []
    const hang = (g: BufferGeometry, x: number, across: boolean) => {
      const mesh = new Mesh(this.keep(g), cloth)
      mesh.position.set(x, WALL_H - 0.02, 0.11)
      mesh.castShadow = mesh.receiveShadow = true
      mesh.visible = false
      holder.add(mesh)
      parts.push({ mesh, across })
    }
    if (kind === 'curtains') {
      // Two lengths of folds, each gathered to its own end.
      const half = width / 2 + 0.12
      const drop = WALL_H - 0.04
      for (const to of [1, -1]) {
        const folds = Math.max(4, Math.round(half / 0.11))
        const slats = Array.from({ length: folds }, (_, k) => new CylinderGeometry(half / folds / 1.7, half / folds / 1.7, drop, 8).translate(to * (half / folds) * (k + 0.5), -drop / 2, 0))
        hang(join(slats), -to * half, true)
      }
    } else if (kind === 'blinds') {
      const rows = Math.max(4, Math.round(h / 0.075))
      hang(join(Array.from({ length: rows }, (_, k) => new BoxGeometry(width - 0.03, 0.012, 0.055).rotateX(0.5).translate(0, -(h / rows) * (k + 0.5), 0))), 0, false)
    } else hang(new BoxGeometry(width - 0.02, h - 0.02, 0.02).translate(0, -(h - 0.02) / 2, 0), 0, false)
    this.shades.set(i, { parts, own: v.shade !== 'none', at: 0 })
  }

  private addDoor(i: number, o: OpeningLook, holder: Group, put: Put, glass: Material) {
    const { v, width } = o
    const h = WALL_H - 0.05
    holder.updateMatrixWorld()
    const set = (g: BufferGeometry) => g.applyMatrix4(holder.matrixWorld)
    const frame = this.paint(o.room, v.frame as string)
    for (const x of [-1, 1]) put(set(box([(x * (width + 0.05)) / 2, 0, 0], [0.05, WALL_H + 0.012, 0.23])), frame)
    const paint = this.paint(o.room, v.color as string)
    const shut = leavesOf(v, 0)
    const leaves = shut.map((leaf) => {
      const g = new Group()
      const w = leaf.width - 0.012
      const solid: BufferGeometry[] = []
      if (v.look === 'glass' || v.look === 'grid') {
        const grid = v.look === 'grid'
        solid.push(...this.rails(w, h, 0.06, 0.04, grid ? Math.max(2, Math.round(w / 0.35)) : 1, grid ? 4 : 1, 0.025))
        const pane = new Mesh(this.keep(box([0, 0.05, 0], [w - 0.1, h - 0.1, 0.012])), glass)
        g.add(pane)
      } else {
        solid.push(box([0, 0, 0], [w, h, 0.04]))
        if (v.look === 'panel') {
          // Raised fields, as many across and up as suit its size.
          const [cols, rows] = [Math.max(1, Math.round(w / 0.55)), v.way === 'garage' ? 4 : 2]
          const [pw, ph] = [w / cols, h / rows]
          for (let c = 0; c < cols; c++) for (let r = 0; r < rows; r++) solid.push(box([-w / 2 + pw * (c + 0.5), ph * r + 0.06, 0], [pw - 0.14, ph - 0.12, 0.056], 0.012))
        }
      }
      const mesh = new Mesh(this.keep(join(solid)), paint)
      mesh.castShadow = mesh.receiveShadow = true
      g.add(mesh)
      g.position.y = 0.015
      holder.add(g)
      return g
    })
    // A door nothing watches: one to the garden is shut, a hinged one between rooms stands ajar.
    const idle = o.outside || v.way === 'garage' || v.way === 'sliding' ? 0 : 0.85
    this.doors.set(i, { leaves, place: (open) => leavesOf(v, open), at: idle, idle })
    this.placeDoor(i, idle)
  }
  private placeDoor(i: number, open: number) {
    const d = this.doors.get(i)!
    d.place(open).forEach((leaf, k) => {
      const g = d.leaves[k]!
      g.position.set(leaf.x, 0.015 + (WALL_H - 0.05) * (1 - leaf.rise), leaf.z)
      g.rotation.y = leaf.turn
      g.scale.y = leaf.rise
    })
  }

  private addLamp(index: number, b: BodyOf<'lamp'>, put: Put) {
    const { v } = b
    const [x, y, z] = b.at
    const k = v.size as number
    const at = new Vector3(x, y, z)
    const shade = this.keep(new MeshBasicMaterial({ color: v.color as string }))
    const metal = this.paint(b.room, v.frame as string)
    const turn = Math.atan2(b.normal[0], b.normal[1])
    const n = v.fixture === 'strip' ? 1 : (v.count as number)
    let halo = 0.9 * k
    let [power, falloff] = [4, 1.4]
    if (v.fixture === 'ceiling') [power, falloff, halo] = [3.4, 0.55, 0.8 * k]
    else if (v.fixture === 'pendant') [power, falloff, halo] = [4.6, 1, 1.1 * k]
    else if (v.fixture === 'floor') [power, falloff, halo] = [4.6, 1.3, 1.6 * k]
    else if (v.fixture === 'strip') [power, falloff, halo] = [3.2, 1, 0.7]
    let glow: SpriteMaterial | null = null
    for (let i = 0; i < n; i++) {
      // Several lamps in a row are one light: they share its color and its switch.
      const along = n > 1 ? ((v.length as number) * (i / (n - 1) - 0.5)) : 0
      const [px, pz] = [x + Math.cos(turn) * along, z - Math.sin(turn) * along]
      const piece = (g: BufferGeometry, dy = 0) => g.rotateY(turn).translate(px, y + dy, pz)
      const rod = (from: number, to: number, r = 0.014) => put(new CylinderGeometry(r, r, to - from, 10).translate(px, (from + to) / 2, pz), metal)
      if (v.fixture === 'strip') put(piece(new BoxGeometry(v.length as number, 0.025, 0.025)), shade)
      else if (v.fixture === 'wall') {
        put(piece(v.shape === 'globe' ? new IcosahedronGeometry(0.09 * k, 2).translate(0, 0, 0.06 * k) : new RoundedBoxGeometry(0.13 * k, 0.24 * k, 0.07, 2, 0.03).translate(0, 0, 0.01)), shade)
      } else {
        const wide = v.fixture === 'floor' ? 0.23 : v.fixture === 'table' ? 0.13 : 0.17
        if (v.shape === 'disc') put(piece(new CylinderGeometry(wide * k, wide * k, 0.035, 28)), shade)
        else if (v.shape === 'drum') put(piece(new CylinderGeometry(wide * 0.8 * k, wide * k, wide * 1.3 * k, 28)), shade)
        else if (v.shape === 'cone') put(piece(new CylinderGeometry(wide * 0.3 * k, wide * k, wide * 1.05 * k, 28)), shade)
        else put(piece(new IcosahedronGeometry((v.shape === 'bare' ? 0.045 : wide * 0.8) * k, 2)), shade)
        if (v.fixture === 'pendant') rod(y + 0.07 * k, y + 0.6, 0.007)
        if (v.fixture === 'floor') {
          put(new CylinderGeometry(0.14 * k, 0.16 * k, 0.03, 24).translate(px, 0.02, pz), metal)
          rod(0.03, y - 0.05 * k)
        }
        if (v.fixture === 'table') put(new CylinderGeometry(0.03 * k, 0.06 * k, 0.15 * k, 16).translate(px, y - 0.16 * k, pz), metal)
      }
      const spot = this.halo(new Vector3(px, y, pz), halo, glow)
      glow = spot
    }
    // The light comes from just in front of a lamp on a wall, or just under one overhead.
    const from = at.clone()
    if (v.fixture === 'wall' || v.fixture === 'strip') from.add(new Vector3(b.normal[0] * 0.3, 0.05, b.normal[1] * 0.3))
    else if (v.fixture === 'ceiling') from.y -= 0.15
    else from.y += 0.03
    this.lamps.push({ index, zone: b.room ?? OUT, at: from, power, falloff, shade, off: new Color(v.color as string), halo: glow!, color: new Color('#000'), level: 0 })
  }

  private addScreen(index: number, b: BodyOf<'tv'>, put: Put) {
    const { v } = b
    const turn = Math.atan2(b.normal[0], b.normal[1])
    const [x, y, z] = b.at
    const [w, h] = [(v.inches as number) * 0.0254 * 0.872, (v.inches as number) * 0.0254 * 0.49]
    const frame = this.paint(b.room, v.frame as string)
    const piece = (g: BufferGeometry) => put(g.rotateY(turn).translate(x, y, z), frame)
    piece(new RoundedBoxGeometry(w + 0.05, h + 0.05, 0.05, 2, 0.015))
    if (v.mount === 'stand') {
      piece(new BoxGeometry(0.05, 0.08, 0.03).translate(0, -h / 2 - 0.04, 0))
      piece(new BoxGeometry(Math.max(0.2, w * 0.4), 0.012, 0.18).translate(0, -h / 2 - 0.065, 0))
    } else if (v.mount === 'legs') {
      for (const s of [-1, 1]) for (const d of [-0.16, 0.16]) piece(new BoxGeometry(0.03, y - h / 2 + 0.02, 0.03).rotateX(-d * 0.8).translate(s * w * 0.32, -h / 2 - (y - h / 2) / 2, d * 0.7))
    }
    const material = this.keep(new MeshBasicMaterial({ color: '#07090c' }))
    const mesh = new Mesh(this.keep(new PlaneGeometry(w, h)), material)
    mesh.rotation.y = turn
    mesh.position.set(x + b.normal[0] * 0.028, y, z + b.normal[1] * 0.028)
    this.house.add(mesh)
    const from = new Vector3(x + b.normal[0] * 0.6, y, z + b.normal[1] * 0.6)
    const none = this.keep(new MeshBasicMaterial())
    const lamp: Lamp = { index, zone: b.room ?? OUT, at: from, power: 0.7 + w * 0.7, falloff: 1.2, shade: none, off: new Color(), halo: this.keep(new SpriteMaterial()), color: new Color('#6f93c8'), level: 0 }
    this.lamps.push(lamp)
    this.screens.set(index, { material, lamp, shown: '', on: 0 })
  }

  private addSpeaker(b: BodyOf<'speaker'>, put: Put) {
    const { v } = b
    const k = v.size as number
    const turn = Math.atan2(b.normal[0], b.normal[1])
    const body = this.paint(b.room, v.color as string)
    const trim = this.paint(b.room, '#8d979b')
    const piece = (g: BufferGeometry, m: Material) => put(g.scale(k, k, k).rotateY(turn).translate(...b.at), m)
    if (v.look === 'round') {
      piece(new CylinderGeometry(0.07, 0.08, 0.2, 20).translate(0, 0.1, 0), body)
      piece(new CylinderGeometry(0.066, 0.07, 0.012, 20).translate(0, 0.206, 0), trim)
      return
    }
    const [w, h, d] = v.look === 'bar' ? [1, 0.07, 0.1] : v.look === 'tower' ? [0.22, 1, 0.28] : [0.18, 0.28, 0.2]
    piece(box([0, 0, 0], [w, h, d], 0.015), body)
    if (v.look === 'bar') return
    const cones = v.look === 'tower' ? [0.35, 0.6, 0.84] : [0.09, 0.2]
    cones.forEach((y, i) => piece(new CylinderGeometry(i === cones.length - 1 ? 0.03 : 0.06, i === cones.length - 1 ? 0.03 : 0.06, 0.012, 20).rotateX(Math.PI / 2).translate(0, y, d / 2), trim))
  }

  // ---- pictures drawn here ----

  private texture(key: string, size: number, draw: (g: CanvasRenderingContext2D, s: number, rnd: () => number) => void, repeat = true): Texture {
    const had = this.textures.get(key)
    if (had) return had
    const c = document.createElement('canvas')
    c.width = c.height = size
    let seed = 7
    const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647
    draw(c.getContext('2d')!, size, rnd)
    const t = new CanvasTexture(c)
    t.colorSpace = SRGBColorSpace
    t.anisotropy = 4
    if (repeat) t.wrapS = t.wrapT = RepeatWrapping
    this.textures.set(key, t)
    return t
  }
  private soft(): Texture {
    return this.texture(
      'soft',
      64,
      (g, s) => {
        const r = g.createRadialGradient(s / 2, s / 2, s * 0.1, s / 2, s / 2, s / 2)
        r.addColorStop(0, '#ffff')
        r.addColorStop(1, '#fff0')
        g.fillStyle = r
        g.fillRect(0, 0, s, s)
      },
      false,
    )
  }
  /** A floor's usual color, and its pattern in grays for the color to show through. */
  private floor(kind: string): [string, Texture] {
    const speckle = (spread: number) =>
      this.texture(kind, 128, (g, s, rnd) => {
        g.fillStyle = '#fff'
        g.fillRect(0, 0, s, s)
        for (let i = 0; i < 1500; i++) {
          g.fillStyle = `hsl(0 0% ${100 - rnd() * spread}%)`
          g.fillRect(rnd() * s, rnd() * s, 2, 2)
        }
      })
    const slabs = (n: number, joint: string, spread: number) =>
      this.texture(kind, 256, (g, s, rnd) => {
        g.fillStyle = joint
        g.fillRect(0, 0, s, s)
        const w = s / n
        for (let i = 0; i < n * n; i++) {
          g.fillStyle = `hsl(0 0% ${100 - rnd() * spread}%)`
          g.fillRect((i % n) * w + 1.5, Math.floor(i / n) * w + 1.5, w - 3, w - 3)
        }
      })
    switch (kind) {
      case 'tile':
        return ['#d3d8d6', slabs(4, '#bbb', 7)]
      case 'stone':
        return ['#b5aea2', slabs(3, '#b0b0b0', 14)]
      case 'carpet':
        return ['#c9c0b2', speckle(12)]
      case 'grass':
        return ['#5f8650', speckle(26)]
    }
    const wood = this.texture('wood', 512, (g, s, rnd) => {
      for (let r = 0; r < 8; r++) {
        let x = -rnd() * 200
        while (x < s) {
          const w = 170 + rnd() * 160
          g.fillStyle = `hsl(0 0% ${100 - rnd() * 17}%)`
          g.fillRect(x, r * 64, w, 64)
          g.fillStyle = '#0001'
          for (let i = 0; i < 5; i++) g.fillRect(x, r * 64 + rnd() * 62, w, 1)
          g.fillStyle = '#0005'
          g.fillRect(x, r * 64, 1.5, 64)
          x += w
        }
        g.fillStyle = '#0005'
        g.fillRect(0, r * 64, s, 1.5)
      }
    })
    return ['#b98a60', wood]
  }

  // ---- what changes ----

  setState(s: HouseState, at_once = false) {
    this.state = s
    for (const [i, scr] of this.screens) {
      const { art = null, app = null } = s.screens[i] ?? {}
      const shown = `${art ?? ''}|${app?.icon ?? app?.name ?? ''}`
      // Off, it keeps what it had on, to fade out with it.
      if (s.screens[i]?.on && shown !== scr.shown) {
        scr.shown = shown
        void this.show(i, art, app)
      }
    }
    if (at_once || this.still) this.settle(1)
    this.wake()
  }

  /** Puts what's on a TV on its screen, and its color in the room: the picture of what's playing with the
   *  app's logo in a corner, or the logo alone. */
  private async show(i: number, art: string | null, app: AppLook | null) {
    const scr = this.screens.get(i)
    if (!scr) return
    const { shown } = scr
    const [W, H] = [512, 288]
    const c = document.createElement('canvas')
    c.width = W
    c.height = H
    const g = c.getContext('2d')
    if (!g) return
    const plain = () => {
      const fill = g.createLinearGradient(0, 0, W, H)
      fill.addColorStop(0, app ? app.back : '#24407a')
      fill.addColorStop(1, app ? app.back : '#7fb0d8')
      g.fillStyle = fill
      g.fillRect(0, 0, W, H)
    }
    plain()
    let pictured = false
    if (art) {
      try {
        const img = new Image()
        img.src = art
        await img.decode()
        const k = Math.max(W / img.naturalWidth, H / img.naturalHeight)
        g.drawImage(img, (W - img.naturalWidth * k) / 2, (H - img.naturalHeight * k) / 2, img.naturalWidth * k, img.naturalHeight * k)
        g.getImageData(0, 0, 1, 1)
        pictured = true
      } catch {
        // No picture, or one from elsewhere the canvas may not read: the app alone.
        c.width = W
        plain()
      }
    }
    if (app?.icon) {
      let glyph = resolveIcon(app.icon)
      if (glyph.missing) {
        await loadIconSet(app.icon.split(':')[0]!).catch(() => {})
        glyph = resolveIcon(app.icon)
      }
      if (!glyph.missing) {
        const size = pictured ? 52 : 170
        const [x, y] = pictured ? [W - size - 22, H - size - 22] : [(W - size) / 2, (H - size) / 2]
        if (pictured) {
          g.fillStyle = app.back
          g.beginPath()
          g.roundRect(x - 10, y - 10, size + 20, size + 20, 12)
          g.fill()
        }
        g.save()
        g.translate(x, y)
        g.scale(size / 24, size / 24)
        g.fillStyle = app.ink
        g.fill(new Path2D(glyph.path))
        g.restore()
      } else if (!pictured) write(g, app, W, H)
    } else if (app && !pictured) write(g, app, W, H)
    let color = new Color('#6f93c8')
    try {
      const one = document.createElement('canvas')
      one.width = one.height = 1
      const o = one.getContext('2d')!
      o.drawImage(c, 0, 0, 1, 1)
      const [r, gr, b] = o.getImageData(0, 0, 1, 1).data
      // A dark screen still lights the room a little.
      color = srgb([Math.max(38, r!), Math.max(42, gr!), Math.max(54, b!)])
    } catch {
      /* the usual blue */
    }
    if (this.dead || this.screens.get(i) !== scr || scr.shown !== shown) return
    const t = new CanvasTexture(c)
    t.colorSpace = SRGBColorSpace
    t.anisotropy = 4
    const old = scr.material.map
    scr.material.map = t
    scr.material.needsUpdate = true
    old?.dispose()
    scr.lamp.color = color
    this.wake()
  }

  /** Rooms tinted by motion or warmth: a wash over the floor (0 clears it). */
  setTints(tints: Record<string, { color: RGB; strength: number }>) {
    for (const [id, m] of this.tints) {
      const t = tints[id]
      m.opacity = t ? t.strength : 0
      if (t) m.color.copy(srgb(t.color))
    }
    this.house.traverse((o) => {
      if (o instanceof Mesh && [...this.tints.values()].includes(o.material as MeshBasicMaterial)) o.visible = (o.material as MeshBasicMaterial).opacity > 0
    })
    this.wake()
  }

  /** Moves everything `k` of the way to where the state has it; true while there's more to go. */
  private settle(k: number): boolean {
    const s = this.state
    if (!s) return false
    let more = false
    const go = (from: number, to: number) => {
      if (k >= 1 || Math.abs(to - from) < 0.008) return to
      more = true
      return lerp(from, to, k)
    }
    const target = new Color()
    for (const l of this.lamps) {
      if (this.screens.has(l.index)) continue
      const want = s.lamps[l.index]
      if (!want) continue
      l.level = go(l.level, want.level)
      if (want.level > 0) l.color.lerp(target.copy(srgb(want.color)), l.level < 0.05 || k >= 1 ? 1 : k)
    }
    for (const [i, scr] of this.screens) scr.lamp.level = scr.on = go(scr.on, s.screens[i]?.on ? 1 : 0)
    for (const [i, d] of this.doors) {
      const at = go(d.at, s.open[i] ?? d.idle)
      if (at === d.at) continue
      d.at = at
      this.placeDoor(i, at)
      this.renderer.shadowMap.needsUpdate = true
    }
    for (const [i, d] of this.shades) {
      const want = s.shade[i]
      const seen = want !== undefined || d.own
      const at = go(d.at, want ?? 0)
      if (at !== d.at || seen !== d.parts[0]?.mesh.visible) this.renderer.shadowMap.needsUpdate = true
      d.at = at
      for (const { mesh, across } of d.parts) {
        mesh.visible = seen
        if (across) mesh.scale.x = lerp(0.2, 1, at)
        else mesh.scale.y = lerp(0.07, 1, at)
      }
    }
    for (const [i, eye] of this.robots) eye.color.set(s.busy[i] ? '#6fe09a' : '#59626b')
    return more
  }

  /** The sky, the sun and the lamps, as they are now. */
  private light() {
    const s = this.state
    if (!s || !this.plan) return
    const el = s.sun.elevation
    const night = 1 - smooth(el, -9, 9)
    // By night the same light is the moon, high and faint, so shadows never swing below the ground.
    const up = (Math.max(18, Math.min(62, el > -4 ? el : 48)) * Math.PI) / 180
    const az = (s.sun.azimuth * Math.PI) / 180
    const r = Math.hypot(this.plan.w, this.plan.d) + 8
    const pos = new Vector3(Math.sin(az) * Math.cos(up) * r + this.plan.mid[0], Math.sin(up) * r, -Math.cos(az) * Math.cos(up) * r + this.plan.mid[1])
    if (pos.distanceTo(this.sun.position) > r * 0.01) {
      this.sun.position.copy(pos)
      this.renderer.shadowMap.needsUpdate = true
    }
    this.sun.color.copy(along([[-8, '#7f98d6'], [-1, '#a99ac6'], [4, '#ffae78'], [18, '#ffe2bd'], [40, '#fff6e6']], el))
    this.sun.intensity = lerp(3.1, 0.7, night)
    this.sky.color.copy(along([[-10, '#7f93c4'], [0, '#b9a3bd'], [12, '#e6edf6']], el))
    this.sky.groundColor.copy(along([[-10, '#39405c'], [12, '#a89c8c']], el))
    this.sky.intensity = lerp(1.7, 1.05, night)
    this.renderer.toneMappingExposure = lerp(0.95, 1.2, night)
    const dim = lerp(0.4, 1, night)

    const byZone = new Map<string, Lamp[]>()
    const white = new Color('#fff')
    const dark = lerp(0.75, 0.22, night)
    for (const l of this.lamps) {
      l.halo.color.copy(l.color)
      l.halo.opacity = this.screens.has(l.index) ? 0 : 0.5 * Math.min(1, l.level * 1.6) * dim
      l.shade.color.copy(l.off).multiplyScalar(dark).lerp(l.color.clone().lerp(white, 0.35).multiplyScalar(1.4), Math.min(1, l.level * 2.5))
      if (l.level <= 0) continue
      const list = byZone.get(l.zone)
      if (list) list.push(l)
      else byZone.set(l.zone, [l])
    }
    for (const [id, z] of this.zones) {
      const on = (byZone.get(id) ?? []).sort((a, b) => b.level * b.power - a.level * a.power)
      for (let i = 0; i < SLOTS; i++) {
        const l = on[i]
        if (!l) {
          z.c.value[i]!.set(0, 0, 0, 1)
          continue
        }
        z.p.value[i]!.copy(l.at)
        // A dimmed lamp still looks lit: half as bright reads as much more than half.
        const k = l.power * Math.pow(l.level, 0.7) * dim
        z.c.value[i]!.set(l.color.r * k, l.color.g * k, l.color.b * k, l.falloff)
      }
    }
    for (const scr of this.screens.values()) scr.material.color.setScalar(lerp(0.02, 1.1, scr.on))
  }

  // ---- looking ----

  get current(): View {
    return this.goal ?? this.view
  }
  /** Looks from somewhere else: at once (a drag), or gliding there. */
  look(v: View, glide = false) {
    if (glide && !this.still) this.goal = v
    else {
      this.view = v
      this.goal = null
    }
    this.wake()
  }
  /** The whole house, from where it's now looked at. */
  whole(): View {
    return { ...this.current, zoom: 1, x: this.plan?.mid[0] ?? 0, z: this.plan?.mid[1] ?? 0 }
  }
  /** Close enough that a room fills most of the card. */
  roomView(id: string): View | null {
    const r = this.plan?.rooms.find((x) => x.id === id)
    if (!r || !this.plan) return null
    const xs = r.pts.map((p) => p[0])
    const zs = r.pts.map((p) => p[1])
    const [x0, x1, z0, z1] = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)]
    const zoom = Math.min(4, Math.max(1.2, Math.hypot(this.plan.w, this.plan.d) / (Math.hypot(x1 - x0, z1 - z0) + 1.6)))
    return { ...this.current, zoom, x: (x0 + x1) / 2, z: (z0 + z1) / 2 }
  }
  /** The room under a point on the canvas (0 to 1 from its left and top). */
  roomUnder(x: number, y: number): string | null {
    if (!this.plan) return null
    const p = new Vector3(x * 2 - 1, 1 - y * 2, 0.5).unproject(this.camera)
    const d = p.sub(this.camera.position)
    if (d.y >= 0) return null
    const k = -this.camera.position.y / d.y
    const at: P2 = [this.camera.position.x + d.x * k, this.camera.position.z + d.z * k]
    return this.plan.rooms.find((r) => inside(r.pts, at))?.id ?? null
  }

  resize(w: number, h: number) {
    if (!w || !h || this.dead) return
    this.size = [w, h]
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, this.lite ? 1 : 2))
    this.renderer.setSize(w, h, false)
    this.camera.aspect = w / h
    this.measure()
    this.wake()
  }

  /** How far back the whole house just fits, whichever way it's turned (near enough). */
  private measure() {
    if (!this.plan) return
    const [hw, hd] = [this.plan.w / 2 + 0.4, this.plan.d / 2 + 0.4]
    const round = Math.hypot(hw, hd) * 0.88
    const pts = [...[-1, 1].flatMap((a) => [-1, 1].map((b) => new Vector3(a * hw, 0, b * hd))), ...Array.from({ length: 12 }, (_, i) => new Vector3(Math.cos(i * 0.524) * round, 0, Math.sin(i * 0.524) * round))]
    const mid = new Vector3(this.plan.mid[0], 0, this.plan.mid[1])
    const fits = (dist: number) => {
      this.aim({ ...HOME, zoom: 1, x: mid.x, z: mid.z }, dist)
      return pts.every((p) => [0, WALL_H].every((y) => {
        const q = p.clone().add(mid).setY(y).project(this.camera)
        return Math.abs(q.x) < 0.96 && Math.abs(q.y) < 0.94
      }))
    }
    let [lo, hi] = [2, 400]
    for (let i = 0; i < 18; i++) {
      const m = (lo + hi) / 2
      if (fits(m)) hi = m
      else lo = m
    }
    this.fit = hi
  }

  private aim(v: View, dist = this.fit / v.zoom) {
    const c = Math.cos(v.pitch)
    const y = 0.35
    this.camera.position.set(v.x + Math.sin(v.yaw) * c * dist, y + Math.sin(v.pitch) * dist, v.z + Math.cos(v.yaw) * c * dist)
    this.camera.near = Math.max(0.2, dist / 30)
    this.camera.far = dist * 4 + 40
    this.camera.updateProjectionMatrix()
    this.camera.lookAt(v.x, y, v.z)
    this.camera.updateMatrixWorld()
  }

  // ---- drawing ----

  private wake() {
    if (!this.frame && !this.dead) this.frame = requestAnimationFrame(this.draw)
  }

  private draw = (now: number) => {
    this.frame = 0
    if (this.dead || !this.plan || !this.size[0]) return
    const gap = now - this.last
    const running = this.last > 0 && gap < 400
    const dt = running ? Math.min(0.1, gap / 1000) : 0.016
    let more = this.settle(this.still ? 1 : Math.min(1, dt * 7))
    if (this.goal) {
      this.view = eased(this.view, this.goal, Math.min(1, dt * 6))
      if (near(this.view, this.goal)) {
        this.view = this.goal
        this.goal = null
      } else more = true
    }
    this.aim(this.view)
    this.light()
    this.renderer.render(this.scene, this.camera)
    const v = new Vector3()
    this.on.drawn((p) => {
      v.set(p[0], p[1], p[2]).project(this.camera)
      return [v.x * 0.5 + 0.5, 0.5 - v.y * 0.5]
    })
    if (running) this.judge(gap)
    this.last = more ? now : 0
    if (more) this.wake()
  }

  /** Watches frames drawn back to back. A slow screen first gets fewer pixels and no shadows; one
   *  that's still slow is told so, and the card shows the flat plan. */
  private judge(gap: number) {
    this.judged++
    if (gap > SLOW_MS) this.slow++
    if (this.judged < JUDGE) return
    const bad = this.slow > JUDGE * 0.6
    this.judged = this.slow = 0
    if (!bad) return
    if (this.lite) return this.on.failed('slow')
    this.lite = true
    this.sun.castShadow = false
    this.resize(...this.size)
  }
}

/** An app's name across a screen, for one with no logo. */
function write(g: CanvasRenderingContext2D, app: AppLook, w: number, h: number) {
  g.fillStyle = app.ink
  g.textAlign = 'center'
  g.textBaseline = 'middle'
  let size = 84
  do g.font = `700 ${size}px system-ui, sans-serif`
  while (g.measureText(app.name).width > w * 0.86 && (size -= 6) > 24)
  g.fillText(app.name, w / 2, h / 2, w * 0.9)
}

/** Several shapes as one. */
function join(list: BufferGeometry[]): BufferGeometry {
  const flat = list.map((g) => (g.index ? g.toNonIndexed() : g))
  const out = mergeGeometries(flat)
  for (const g of [...list, ...flat]) g.dispose()
  return out
}

/** A box standing on `at` (its bottom's middle). */
function box([x, y, z]: V3, [w, h, d]: V3, r = 0): BufferGeometry {
  const g = r ? new RoundedBoxGeometry(w, h, d, 2, Math.min(r, w / 2.01, h / 2.01, d / 2.01)) : new BoxGeometry(w, h, d)
  return g.translate(x, y + h / 2, z)
}

function solid(p: Part): BufferGeometry {
  if (p.s === 'box') return box(p.at, p.size, p.r)
  if (p.s === 'ball') return new IcosahedronGeometry(p.r, 1).translate(...p.at)
  return new CylinderGeometry(p.r1, p.r0, p.h, 20).translate(p.at[0], p.at[1] + p.h / 2, p.at[2])
}

/** Triangles, each flat. */
function faceted(at: Float32Array): BufferGeometry {
  const g = new BufferGeometry()
  g.setAttribute('position', new BufferAttribute(at, 3))
  g.setAttribute('uv', new BufferAttribute(new Float32Array((at.length / 3) * 2), 2))
  g.computeVertexNormals()
  return g
}

/** A wall: four corners on the ground, raised from `y0` to `y1`. */
function prism(base: [P2, P2, P2, P2], y0: number, y1: number): BufferGeometry {
  // Facing out, whichever way round the corners were given.
  let turn = 0
  base.forEach(([x, z], i) => {
    const [nx, nz] = base[(i + 1) % 4]!
    turn += x * nz - nx * z
  })
  const b = turn > 0 ? base : ([...base].reverse() as typeof base)
  const pos: number[] = []
  const tri = (...v: V3[]) => pos.push(...v.flat())
  const at = (i: number, y: number): V3 => [b[i % 4]![0], y, b[i % 4]![1]]
  for (let i = 0; i < 4; i++) {
    tri(at(i, y0), at(i, y1), at(i + 1, y0))
    tri(at(i + 1, y0), at(i, y1), at(i + 1, y1))
  }
  tri(at(0, y1), at(2, y1), at(1, y1))
  tri(at(0, y1), at(3, y1), at(2, y1))
  const g = new BufferGeometry()
  g.setAttribute('position', new BufferAttribute(new Float32Array(pos), 3))
  g.setAttribute('uv', new BufferAttribute(new Float32Array((pos.length / 3) * 2), 2))
  g.computeVertexNormals()
  return g
}

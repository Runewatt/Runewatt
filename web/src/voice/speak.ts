// Speaking answers aloud (docs/voice.md, step 5): whether quick actions on this device say their
// answers through the preferred pipeline's text-to-speech. Off until turned on in Settings › Voice.
import { ref, watch } from 'vue'

const KEY = 'runewatt.voice.speak'

function saved(): boolean {
  try {
    return localStorage.getItem(KEY) === '1'
  } catch {
    return false
  }
}

export const speakAnswers = ref(saved())
watch(speakAnswers, (on) => {
  try {
    localStorage.setItem(KEY, on ? '1' : '0')
  } catch {
    /* private mode: for this visit only */
  }
})

let playing: HTMLAudioElement | null = null
/** Play a spoken answer, stopping the one before. */
export function playAnswer(url: string) {
  playing?.pause()
  playing = new Audio(url)
  void playing.play().catch(() => {})
}

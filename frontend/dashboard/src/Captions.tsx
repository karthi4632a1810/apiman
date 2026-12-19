import { useEffect, useMemo, useState } from "react";
import { Volume2, VolumeX, X } from "lucide-react";
import { phrases } from "./callPresentation";

const NATURAL_VOICE_HINTS: Array<[RegExp, number]> = [
  [/online \(natural\)/i, 120],
  [/\bnatural\b/i, 105],
  [/\bneural\b/i, 100],
  [/google\s+(uk english female|us english|uk english male|हिन्दी)/i, 92],
  [/google\s+/i, 78],
  [/\b(enhanced|premium|wavenet|studio)\b/i, 90],
  [/\b(aria|jenny|sonia|libby|ava|allison|samantha|neerja|prabhat|rishi|veena|karen|moira|tessa|daniel|guy|serena)\b/i, 72],
];

const ROBOTIC_VOICE_HINTS = /\b(espeak|festival|fred|zarvox|albert|bells|boing|bubbles|cellos|deranged|hysterical|pipe organ|whisper|compact|bad news|good news|trinoids)\b/i;

function pickNaturalVoice(voices: SpeechSynthesisVoice[], preferredLang?: string): SpeechSynthesisVoice | undefined {
  if (!voices.length) return undefined;
  const langPrefix = (preferredLang || navigator.language || "en").slice(0, 2).toLowerCase();
  let best: SpeechSynthesisVoice | undefined;
  let bestScore = -1;
  for (const voice of voices) {
    if (ROBOTIC_VOICE_HINTS.test(voice.name)) continue;
    let score = 0;
    const vLang = voice.lang.toLowerCase();
    if (vLang === (preferredLang || navigator.language || "en-US").toLowerCase()) score += 45;
    else if (vLang.startsWith("en-in") || vLang.startsWith("en-gb") || vLang.startsWith("en-us")) score += 32;
    else if (vLang.startsWith(langPrefix)) score += 28;
    else if (vLang.startsWith("en")) score += 20;
    if (!voice.localService) score += 14;
    for (const [pattern, weight] of NATURAL_VOICE_HINTS) {
      if (pattern.test(voice.name)) {
        score += weight;
        break;
      }
    }
    if (score > bestScore) {
      bestScore = score;
      best = voice;
    }
  }
  return best ?? voices.find((v) => !ROBOTIC_VOICE_HINTS.test(v.name)) ?? voices[0];
}

export function toSpokenText(raw: string): string {
  return raw
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/https?:\/\/\S+/g, "link")
    .replace(/(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2})(?::\d{2})?/g, (_m, y, mo, d, h, mi) => {
      const dt = new Date(Number(y), Number(mo) - 1, Number(d), Number(h), Number(mi));
      if (Number.isNaN(dt.getTime())) return `${y}-${mo}-${d}`;
      return dt.toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: mi === "00" ? undefined : "2-digit" });
    })
    .replace(/\bUPSTREAM_HTTP_(\d+)\b/gi, "upstream HTTP $1")
    .replace(/\bWATI\b/g, "Wati")
    .replace(/\bAPI\b/g, "A P I")
    .replace(/\bPDFs?\b/g, (m) => (m.endsWith("s") ? "PDF files" : "PDF"))
    .replace(/\b(\d+)\s*ms\b/gi, "$1 milliseconds")
    .replace(/%/g, " percent")
    .replace(/[·|•]+/g, ", ")
    .replace(/_/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

export function Captions({
  answer,
  voice,
  visible,
  onToggleVoice,
  onDismiss,
}: {
  answer: string;
  voice: boolean;
  visible: boolean;
  onToggleVoice?: () => void;
  onDismiss?: () => void;
}) {
  const parts = useMemo(() => phrases(answer), [answer]);
  const [index, setIndex] = useState(0);
  const [voices, setVoices] = useState<SpeechSynthesisVoice[]>(() =>
    typeof window !== "undefined" && window.speechSynthesis
      ? window.speechSynthesis.getVoices()
      : [],
  );
  const [hiddenAfterDone, setHiddenAfterDone] = useState(false);
  const phrase = parts[index];

  useEffect(() => {
    setIndex(0);
    setHiddenAfterDone(false);
  }, [answer]);

  useEffect(() => {
    if (typeof window === "undefined" || !window.speechSynthesis) return;
    const sync = () => setVoices(window.speechSynthesis.getVoices());
    sync();
    window.speechSynthesis.addEventListener?.("voiceschanged", sync);
    return () => window.speechSynthesis.removeEventListener?.("voiceschanged", sync);
  }, []);

  useEffect(() => {
    if (!phrase) {
      if (parts.length > 0) {
        const doneTimer = window.setTimeout(() => setHiddenAfterDone(true), 2400);
        return () => clearTimeout(doneTimer);
      }
      return;
    }
    let done = false;
    let pauseTimer: number | undefined;
    let speech: SpeechSynthesisUtterance | undefined;
    const advance = (pauseMs = 0) => {
      if (done) return;
      done = true;
      if (pauseMs > 0) {
        pauseTimer = window.setTimeout(() => setIndex((i) => i + 1), pauseMs);
      } else {
        setIndex((i) => i + 1);
      }
    };
    const words = phrase.split(/\s+/).filter(Boolean).length;
    const readDelay = Math.max(2200, Array.from(phrase).length * 58, words * 340);
    let timer = window.setTimeout(() => advance(120), readDelay);

    if (voice && typeof window !== "undefined" && window.speechSynthesis && window.SpeechSynthesisUtterance) {
      const spoken = toSpokenText(phrase);
      if (spoken) {
        speech = new SpeechSynthesisUtterance(spoken);
        const picked = pickNaturalVoice(voices);
        if (picked) {
          speech.voice = picked;
          speech.lang = picked.lang;
        }
        speech.rate = picked && /natural|neural|google/i.test(picked.name) ? 0.98 : 0.93;
        speech.pitch = 1.02;
        speech.volume = 0.96;
        clearTimeout(timer);
        timer = window.setTimeout(() => advance(120), readDelay * 3 + 3500);
        speech.onend = () => advance(170);
        speech.onerror = () => {
          clearTimeout(timer);
          if (!done) timer = window.setTimeout(() => advance(120), readDelay);
        };
        try {
          window.speechSynthesis.cancel();
          window.speechSynthesis.speak(speech);
        } catch {
          clearTimeout(timer);
          timer = window.setTimeout(() => advance(120), readDelay);
        }
      }
    }

    return () => {
      done = true;
      clearTimeout(timer);
      if (pauseTimer) clearTimeout(pauseTimer);
      if (speech) {
        speech.onend = speech.onerror = null;
        try {
          window.speechSynthesis.cancel();
        } catch {
          // Ignore browser cancellation errors.
        }
      }
    };
  }, [index, phrase, voice, voices, parts.length]);

  if (!visible || !parts.length || hiddenAfterDone) return null;
  const currentText = phrase ?? parts[parts.length - 1];
  const finished = !phrase;

  return (
    <aside
      aria-live="polite"
      aria-label="Assistant subtitle"
      className={"guide-caption" + (finished ? " finished" : "") + (voice ? " is-speaking" : "")}
    >
      <div className="guide-caption-bar">
        <span className="guide-caption-meta">
          <span className="guide-caption-wave" aria-hidden>
            <i />
            <i />
            <i />
            <i />
          </span>
          <small>
            APIMAN · {Math.min(index + 1, parts.length)} / {parts.length}
          </small>
        </span>
        <span className="guide-caption-actions">
          {onToggleVoice && (
            <button
              type="button"
              aria-label={voice ? "Mute voice" : "Hear voice"}
              aria-pressed={voice}
              title={voice ? "Mute voice (keep subtitles)" : "Read subtitles aloud"}
              onClick={onToggleVoice}
            >
              {voice ? <Volume2 size={13} /> : <VolumeX size={13} />}
            </button>
          )}
          {onDismiss && (
            <button
              type="button"
              aria-label="Dismiss subtitle"
              title="Dismiss subtitle"
              onClick={onDismiss}
            >
              <X size={13} />
            </button>
          )}
        </span>
      </div>
      <div className="guide-caption-text" key={index}>
        {index > 0 && !finished && <span className="outgoing">{parts[index - 1]}</span>}
        <span className="active-line">{currentText}</span>
      </div>
    </aside>
  );
}

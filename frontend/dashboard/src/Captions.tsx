import { useState, useMemo, useEffect } from "react";
import { phrases } from "./callPresentation";
export function Captions({
  answer,
  voice,
  visible,
}: {
  answer: string;
  voice: boolean;
  visible: boolean;
}) {
  const parts = useMemo(() => phrases(answer), [answer]);
  const [index, setIndex] = useState(0);
  const phrase = parts[index];
  useEffect(() => {
    if (!phrase) return;
    let done = false,
      speech: SpeechSynthesisUtterance | undefined;
    const advance = () => {
      if (!done) {
        done = true;
        setIndex((i) => i + 1);
      }
    };
    const delay = Math.max(
      2200,
      Array.from(phrase).length * 67,
      phrase.split(" ").length * 390,
    );
    let timer = window.setTimeout(advance, delay);
    if (voice && window.speechSynthesis && window.SpeechSynthesisUtterance) {
      speech = new SpeechSynthesisUtterance(phrase);
      clearTimeout(timer);
      timer = window.setTimeout(advance, delay * 3 + 3000);
      speech.onend = advance;
      speech.onerror = () => {
        if (!done) {
          clearTimeout(timer);
          timer = window.setTimeout(advance, delay);
        }
      };
      speechSynthesis.speak(speech);
    }
    return () => {
      done = true;
      clearTimeout(timer);
      if (speech) {
        speech.onend = speech.onerror = null;
        speechSynthesis.cancel();
      }
    };
  }, [index, phrase, voice]);
  if (!visible || (!phrase && !index)) return null;
  return (
    <aside
      aria-hidden="true"
      className={"guide-caption" + (!phrase ? " finished" : "")}
    >
      <small>
        APIMAN · {Math.min(index + 1, parts.length)} / {parts.length}
      </small>
      <div key={index}>
        {index > 0 && <span className="outgoing">{parts[index - 1]}</span>}
        <span>{phrase}</span>
      </div>
    </aside>
  );
}

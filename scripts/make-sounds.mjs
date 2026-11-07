#!/usr/bin/env node
// Synthesizes the bundled cue sounds as 16-bit 22.05 kHz mono WAV files from
// plain sine tones. Own work, Apache-2.0.
//
//   node scripts/make-sounds.mjs

import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const RATE = 22050;
const OUT = join(dirname(fileURLToPath(import.meta.url)), "..", "apps", "desktop", "src-tauri", "sounds");

// [frequency Hz, milliseconds]; frequency 0 is a gap.
const CUES = {
  "power-on.wav": [[523, 120], [659, 120], [784, 180]],
  "frame-from-pc.wav": [[880, 40]],
  "round-start.wav": [[1000, 700]],
  "stop.wav": [[600, 350]],
  "last-seconds.wav": [[1200, 100], [0, 80], [1200, 100], [0, 80], [1200, 100]],
  "tech-pause-end.wav": [[700, 150], [0, 60], [700, 150]],
  "equipment-end.wav": [[500, 150], [0, 60], [500, 150], [0, 60], [500, 150]],
  "doctor-end.wav": [[400, 400], [0, 80], [400, 400]],
  "tul-a.wav": [[800, 200]],
  "tul-b.wav": [[800, 120], [0, 80], [800, 120]],
  "tul-c.wav": [[800, 120], [0, 80], [800, 120], [0, 80], [800, 120]],
  "tul-d.wav": [[800, 120], [0, 80], [800, 120], [0, 80], [800, 120], [0, 80], [800, 120]],
};

function samples(tones) {
  const out = [];
  for (const [freq, ms] of tones) {
    const n = Math.round((RATE * ms) / 1000);
    const fade = Math.min(Math.round(RATE * 0.005), Math.floor(n / 2));
    for (let i = 0; i < n; i++) {
      const env = Math.min(1, i / fade, (n - 1 - i) / fade);
      const v = freq === 0 ? 0 : Math.sin((2 * Math.PI * freq * i) / RATE) * 0.5 * env;
      out.push(Math.round(v * 32767));
    }
  }
  return out;
}

function wav(pcm) {
  const data = pcm.length * 2;
  const b = Buffer.alloc(44 + data);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + data, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20); // PCM
  b.writeUInt16LE(1, 22); // mono
  b.writeUInt32LE(RATE, 24);
  b.writeUInt32LE(RATE * 2, 28);
  b.writeUInt16LE(2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(data, 40);
  pcm.forEach((s, i) => b.writeInt16LE(s, 44 + i * 2));
  return b;
}

mkdirSync(OUT, { recursive: true });
for (const [name, tones] of Object.entries(CUES)) {
  writeFileSync(join(OUT, name), wav(samples(tones)));
}
console.log(`wrote ${Object.keys(CUES).length} files to ${OUT}`);

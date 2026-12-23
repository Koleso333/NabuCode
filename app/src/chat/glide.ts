// Лента идёт за концом ответа плавно: прибавка высоты сначала гасится сдвигом, потом сдвиг уходит в ноль
const SPEED = 28;
// После долгого кадра ход продолжается, а не догоняет пропущенное рывком
const LONGEST_STEP = 0.018;

type Track = { lag: number; speed: number };
const still = (): Track => ({ lag: 0, speed: 0 });

function decay(track: Track, delta: number) {
  const pull = (track.speed + SPEED * track.lag) * delta, fade = Math.exp(-SPEED * delta);
  [track.lag, track.speed] = [(track.lag + pull) * fade, (track.speed - SPEED * pull) * fade];
  if (Math.abs(track.lag) < 0.3 && Math.abs(track.speed) < 4) track.lag = track.speed = 0;
}

/** Отставание прокрутки (page) и нижней строки ответа (foot) от места, где им пора быть. paint зовётся на каждом кадре хода. */
export function createGlide(paint: () => void) {
  let page = still(), foot = still();
  let frame = 0, last = 0;
  const step = (now: number) => {
    const delta = Math.min(LONGEST_STEP, (now - last) / 1000);
    last = now;
    decay(page, delta);
    decay(foot, delta);
    paint();
    frame = page.lag || foot.lag ? requestAnimationFrame(step) : 0;
  };
  const run = () => { if (!frame && (page.lag || foot.lag)) { last = performance.now(); frame = requestAnimationFrame(step); } };
  return {
    page: () => Math.round(page.lag),
    foot: () => Math.round(foot.lag),
    /** Ответ вырос на grown, из них past — за нижний край; room — сколько всего можно прокрутить. */
    grow(grown: number, past: number, room: number) {
      foot.lag = Math.max(0, foot.lag + grown);
      page.lag = Math.min(room, Math.max(0, page.lag + past));
      run();
    },
    /** Прокрутка пойдёт к концу с этого расстояния. */
    holdPage(lag: number) { page = { lag, speed: 0 }; },
    stopPage() { page = still(); },
    stopFoot() { foot = still(); },
    stop() { cancelAnimationFrame(frame); },
  };
}

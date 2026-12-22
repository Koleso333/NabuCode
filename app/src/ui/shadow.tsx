import { onCleanup, onMount } from "solid-js";
import "./shadow.css";

// Как в CSS box-shadow: сдвиг вниз и диаметр размытия
const OFFSET = 12;
const BLUR = 32;
// Три сигмы размытия и сдвиг: дальше тени уже нет
const REACH = BLUR * 1.5 + OFFSET;
// На почти чёрном фоне шаг дизера стал бы слишком крупным
const DARKEST = 12;

const vertex = `#version 300 es
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;

// Тень latestend: точный гаусс по X (erf), по Y сумма срезов. Дизер разбрасывает пиксели
// между соседними уровнями яркости фона, поэтому ступенек-кругов не видно
const fragment = `#version 300 es
precision highp float;
uniform vec2 size;
uniform vec4 box;
uniform float sigma, corner, opacity, under;
out vec4 color;

float gaussian(float x) { return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma); }

vec2 erf(vec2 x) {
  vec2 s = sign(x), a = abs(x);
  x = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
  x *= x;
  return s - s / (x * x);
}

float shadowX(float x, float y, vec2 extent) {
  float delta = min(extent.y - corner - abs(y), 0.0);
  float curved = extent.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
  vec2 integral = 0.5 + 0.5 * erf((x + vec2(-curved, curved)) * (0.70710678 / sigma));
  return integral.y - integral.x;
}

float shadow(vec2 p) {
  vec2 extent = box.zw * 0.5;
  p -= box.xy + extent;
  float from = clamp(-3.0 * sigma, p.y - extent.y, p.y + extent.y);
  float to = clamp(3.0 * sigma, p.y - extent.y, p.y + extent.y);
  float slice = (to - from) / 8.0;
  float y = from + slice * 0.5, sum = 0.0;
  for (int i = 0; i < 8; i++) { sum += shadowX(p.x, p.y - y, extent) * gaussian(y) * slice; y += slice; }
  return sum;
}

float noise(vec2 p) { return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))); }

void main() {
  float a = shadow(vec2(gl_FragCoord.x, size.y - gl_FragCoord.y)) * opacity;
  float level = floor(under * (1.0 - a) + noise(gl_FragCoord.xy));
  color = vec4(0.0, 0.0, 0.0, clamp(1.0 - level / under, 0.0, 1.0));
}`;

type Painter = { gl: WebGL2RenderingContext; canvas: OffscreenCanvas; at: (name: string) => WebGLUniformLocation | null };
let shared: Painter | null | undefined;

function createPainter(): Painter | null {
  const canvas = new OffscreenCanvas(1, 1);
  const gl = canvas.getContext("webgl2");
  if (!gl) return null;
  const program = gl.createProgram();
  for (const [type, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]] as const) {
    const shader = gl.createShader(type)!;
    gl.shaderSource(shader, text);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return null;
  gl.useProgram(program);
  return { gl, canvas, at: name => gl.getUniformLocation(program, name) };
}

// Один холст на все тени. Потерянный видеокартой создаётся заново
function painter() {
  if (shared === undefined || shared?.gl.isContextLost()) shared = createPainter();
  return shared;
}

function brightness(color: string) {
  const context = new OffscreenCanvas(1, 1).getContext("2d")!;
  context.fillStyle = color;
  context.fillRect(0, 0, 1, 1);
  return Math.max(...context.getImageData(0, 0, 1, 1).data.slice(0, 3));
}

/** Мягкая тень под родителем. Родителю нужны position, свой контекст наложения и overflow: visible. */
export function Shadow() {
  let canvas!: HTMLCanvasElement;
  onMount(() => {
    const host = canvas.parentElement!;
    const theme = getComputedStyle(document.documentElement);
    const under = Math.max(DARKEST, brightness(theme.getPropertyValue("--workspace")));
    const opacity = Number(theme.getPropertyValue("--shadow-strength"));

    const paint = () => {
      const source = painter();
      const width = host.offsetWidth, height = host.offsetHeight;
      if (!width || !height) return;
      host.classList.toggle("plain-shadow", !source);
      if (!source) return;
      const { gl, at } = source;
      const dpr = devicePixelRatio;
      const corner = parseFloat(getComputedStyle(host).borderRadius) * dpr;
      const size = [Math.ceil((width + REACH * 2) * dpr), Math.ceil((height + REACH * 2) * dpr)] as const;
      [canvas.width, canvas.height] = [source.canvas.width, source.canvas.height] = size;
      Object.assign(canvas.style, { left: `${-REACH}px`, top: `${-REACH}px`, width: `${size[0] / dpr}px`, height: `${size[1] / dpr}px` });
      gl.viewport(0, 0, ...size);
      gl.uniform2f(at("size"), ...size);
      gl.uniform4f(at("box"), REACH * dpr, (REACH + OFFSET) * dpr, width * dpr, height * dpr);
      gl.uniform1f(at("sigma"), BLUR / 2 * dpr);
      gl.uniform1f(at("corner"), corner);
      gl.uniform1f(at("opacity"), opacity);
      gl.uniform1f(at("under"), under);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      const context = canvas.getContext("2d")!;
      context.drawImage(source.canvas, 0, 0);
      // Под самим слоем тени нет: холст лежит поверх его фона
      context.globalCompositeOperation = "destination-out";
      context.beginPath();
      context.roundRect(REACH * dpr, REACH * dpr, width * dpr, height * dpr, corner);
      context.fill();
    };
    paint();
    const sizes = new ResizeObserver(paint);
    sizes.observe(host);
    onCleanup(() => sizes.disconnect());
  });
  return <canvas ref={canvas} class="shadow" aria-hidden="true" />;
}

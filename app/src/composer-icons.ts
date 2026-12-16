// Иконки по пиксельной сетке при 100%: контур 1.5px, внешний край на границе пикселя
// (линия на k+0.75), внутренняя половина пикселя мягкая.
const svg = (width: number, height: number, body: string, extra = "") =>
  `<svg width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" fill="none" stroke="currentColor" stroke-width="1.5" ${extra}xmlns="http://www.w3.org/2000/svg">${body}</svg>`;

export const composerIcons = {
  folder: svg(17, 14, `<path d="M8.5 2.75H14.25A2 2 0 0 1 16.25 4.75V11.25A2 2 0 0 1 14.25 13.25H2.75A2 2 0 0 1 0.75 11.25V2.75A2 2 0 0 1 2.75 0.75H6.5Z" stroke-linejoin="round"/>`),
  send: svg(15, 19, `<path d="M7.25 18V1.75M1.5 7.5L7.25 1.75L13 7.5" stroke-linecap="round" stroke-linejoin="round"/>`),
  stop: svg(13, 13, `<rect width="13" height="13" rx="3" fill="currentColor" stroke="none"/>`),
  plus: svg(39, 39, `<path d="M19.25 10V29.5M10 19.25H29.5"/>`),
  check: svg(12, 9, `<path d="M1 4.5L4.25 7.75L11 1" stroke-linecap="round" stroke-linejoin="round"/>`),
};

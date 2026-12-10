// PecaList — Copyright (C) 2026 sapisapio
// SPDX-License-Identifier: GPL-3.0-or-later
import { linkify, linkService, serviceIcon } from './links.js';
import { tipIp } from './blocks.js';

const URL_RE = /h?ttps?:\/\/[^\s<>"'「」『』（）]+|(?<![\w./:@])(?:(?:\d{1,3}\.){3}\d{1,3}|\[[0-9a-f:]+\]):\d{1,5}(?:\/[^\s<>"'「」『』（）]*)?/gi;
const IMAGE_PATH = /\.(?:png|jpe?g|gif|webp|avif|bmp|ico|svg)$/i;

export function shortSiteName(host) {
  const name = host.replace(/^www\d*\./i, '').split('.')[0];
  return name.length > 20 ? name.slice(0, 19) + '…' : name;
}

// 配信者の IP の、指定したポートを開くアドレス。IP かポートが正しくなければ空
export function portUrl(ch, port) {
  const ip = tipIp(ch.tip);
  if (!ip || !/^[\w.:-]+$/.test(ip) || !(port >= 1 && port <= 65535)) return '';
  try { return new URL(`http://${ip.includes(':') ? `[${ip}]` : ip}:${port}/`).href; } catch { return ''; }
}

// 「P7244」のように書いてある（半角の P と5桁までの数字。URL の中は除く）と、配信者のそのポートを開くボタンにする
const PORT_RE = /(?<![A-Za-z0-9_])P(\d{1,5})(?![A-Za-z0-9_])/g;

// 従来の曲情報は維持し、URLだけを表示用に取り出す。HTMLとして解釈しない。
export function channelMedia(ch) {
  const links = [], text = [], seen = new Set();
  let artwork = '';
  for (const value of [ch.trackTitle, ch.trackAlbum, ch.trackArtist, ch.trackUrl]) {
    const source = String(value || '').slice(0, 16384);
    const rest = source.replace(URL_RE, (match) => {
      const raw = (/^https?:/i.test(match) ? match : /^ttps?:/i.test(match) ? 'h' + match : 'http://' + match).replace(/[.,;!?)\]、。]+$/, '');
      let url;
      try { url = new URL(raw); } catch { return match; }
      if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password) return match;
      if (seen.has(url.href)) return '';
      seen.add(url.href);
      if (IMAGE_PATH.test(url.pathname)) {
        if (!artwork) artwork = url.href;
      } else {
        links.push({ url: url.href, label: linkService(url.href)?.label || shortSiteName(url.hostname) });
      }
      return '';
    }).trim();
    if (rest && !text.includes(rest)) text.push(rest);
  }
  if (!ch.info && !ch.event) {
    for (const value of [ch.name, ch.genre, ch.detail, ch.comment, ch.trackTitle, ch.trackAlbum, ch.trackArtist, ch.trackUrl]) {
      for (const m of String(value || '').slice(0, 16384).replace(URL_RE, ' ').matchAll(PORT_RE)) {
        const url = portUrl(ch, Number(m[1]));
        if (!url || seen.has(url)) continue;
        seen.add(url);
        links.push({ url, label: 'ポート' });
      }
    }
  }
  return { artwork, links, text: text.join(' · ') };
}

export function mediaButtons(media) {
  const fragment = document.createDocumentFragment();
  for (const link of media.links) {
    const a = linkify(link.url).firstChild;
    a.classList.add('tag', 'media-link');
    a.href = link.url;
    a.title = link.url;
    a.target = '_blank';
    a.rel = 'noopener noreferrer';
    a.setAttribute('aria-label', `${link.label}を開く：${link.url}`);
    a.lastChild.textContent = link.label; // 最後がサイト名の文字（その前はアイコン）
    fragment.appendChild(a);
  }
  return fragment;
}

// 1行表示用：いちばん先に見つかったリンクを、プラグのアイコンだけで出す
export function plugButton(media) {
  const link = media.links[0];
  if (!link) return null;
  const a = mediaButtons({ links: [link] }).firstChild;
  a.replaceChildren(serviceIcon('plug'));
  a.className = 'lnk tag media-link plug';
  return a;
}

export function artworkImage(media, name) {
  if (!media.artwork) return null;
  const img = document.createElement('img');
  img.className = 'channel-artwork';
  img.alt = `${name}のアイコン`;
  img.loading = 'lazy';
  img.decoding = 'async';
  img.referrerPolicy = 'no-referrer';
  img.addEventListener('error', () => img.remove(), { once: true });
  img.src = media.artwork;
  return img;
}

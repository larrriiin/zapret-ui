(() => {
  'use strict';

  const $ = selector => document.querySelector(selector);
  const all = selector => Array.from(document.querySelectorAll(selector));
  const root = document.documentElement;
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const mobile = matchMedia('(max-width: 800px)');
  const clamp = n => Math.min(1, Math.max(0, n));
  const smooth = n => clamp(n) ** 2 * (3 - 2 * clamp(n));
  const mix = (a, b, t) => a + (b - a) * t;
  const number = n => String(n).padStart(2, '0');

  const header = $('.site-header');
  const nav = $('nav');
  const links = all('nav a');
  const menu = $('.burger');
  const theme = $('.theme');
  const story = $('.story');
  const stage = $('.stage');
  const hero = $('.hero');
  const hint = $('.hero-footer');
  const signal = $('.stage .signal');
  const network = $('.stage .network');
  const packets = all('.packets use').map(node => {
    const x = Number(node.getAttribute('x'));
    const y = Number(node.getAttribute('y'));
    return { node, x, y };
  });
  const previewCounter = $('.preview-nav strong');
  const demo = $('.showcase');
  const marker = $('#features');
  const chapters = all('article');
  const frames = all('article .screen');
  const projector = document.createElement('div');
  projector.className = 'projector';
  const meter = $('.meter');
  const count = $('.meter strong');
  const steps = all('.guide li');
  const guide = $('.guide');
  const setup = $('.setup');
  const about = $('.about');
  const finish = $('.download');
  const aboutTitle = $('.about h2');
  const finalSignal = $('.download .signal');
  const finalTitle = $('.download h2');
  const dialog = $('dialog');
  const enlarged = $('.enlarged');
  const picture = $('.enlarged img');
  const gallery = frames.concat(setup).map(link => link.querySelector('img'));
  const last = frames.length - 1;

  // Bounds of selected controls in the original 1100 × 980 application window.
  // Reuse the same image pixels to lift a detail out of its frame.
  const crops = {
    telegram: [122, 161, 936, 201],
    automations: [122, 172, 936, 98]
  };
  frames.forEach(frame => {
    const bounds = crops[frame.href.split('/').pop().split('.')[0]];
    if (!bounds) return;
    const [x, y, w, h] = bounds;
    const detail = document.createElement('span');
    detail.className = 'detail';
    detail.setAttribute('aria-hidden', 'true');
    Object.assign(detail.style, {
      left: x / 11 + '%', top: y / 9.8 + '%', width: w / 11 + '%', height: h / 9.8 + '%',
      backgroundImage: 'url("' + frame.href + '")',
      backgroundSize: (110000 / w) + '% ' + (98000 / h) + '%',
      backgroundPosition: (100 * x / (1100 - w)) + '% ' + (100 * y / (980 - h)) + '%'
    });
    frame.append(detail);
  });

  function setTheme(light) {
    root.dataset.theme = light ? 'light' : 'dark';
    theme.querySelector('use').setAttribute('href', light ? '#moon' : '#sun');
    theme.setAttribute('aria-label', light ? 'Включить тёмную тему' : 'Включить светлую тему');
    $('meta[name=theme-color]').content = light ? '#f5f3fc' : '#090917';
  }

  function toggleMenu(open) {
    nav.classList.toggle('open', open);
    menu.setAttribute('aria-expanded', String(open));
    menu.querySelector('use').setAttribute('href', open ? '#icon-close' : '#menu');
  }

  root.classList.add('enhanced');
  theme.hidden = false;
  setTheme(root.dataset.theme !== 'dark');
  theme.onclick = () => {
    setTheme(root.dataset.theme !== 'light');
    try { localStorage.setItem('zapret-site-theme', root.dataset.theme); } catch {}
  };
  menu.hidden = !mobile.matches;
  menu.onclick = () => {
    toggleMenu(!nav.classList.contains('open'));
    if (nav.classList.contains('open')) links[0].focus({ preventScroll: true });
  };
  document.addEventListener('click', event => {
    if (!menu.contains(event.target)) toggleMenu(false);
  });
  header.addEventListener('focusout', event => {
    if (!header.contains(event.relatedTarget)) toggleMenu(false);
  });

  // Preserve direct links to the screenshots even without dialog support.
  let slide = 0;
  function showPicture(index) {
    slide = (index + gallery.length) % gallery.length;
    const source = gallery[slide];
    enlarged.classList.remove('zoom');
    picture.src = source.src;
    picture.alt = source.alt;
    $('.gallery span').textContent = source.alt;
  }
  // Keep the full gallery available on demand, without preloading the secondary screens.
  for (const [file, alt] of [
    ['diagnostics', 'Диагностика служб и сетевых настроек Windows'],
    ['traffic', 'Монитор трафика и активные подключения'],
    ['sites', 'Списки сайтов и исключений ZAPRET'],
    ['ips', 'Настройки IP и исключения для подсетей'],
    ['settings', 'Цвета и темы оформления'],
    ['updates', 'Обновление интерфейса и ядра ZAPRET'],
    ['status', 'Состояние компонентов ZAPRET']
  ]) {
    gallery.push({ src: './assets/demo/' + file + '.webp', alt });
  }
  if (dialog.showModal) {
    for (const link of frames.concat(setup)) {
      link.onclick = event => {
        if (event.ctrlKey || event.metaKey || event.shiftKey) return;
        event.preventDefault();
        showPicture(gallery.indexOf(link.querySelector('img')));
        dialog.showModal();
      };
    }
  }
  $('.close').onclick = () => dialog.close();
  $('.gallery .prev').onclick = () => showPicture(slide - 1);
  $('.gallery .next').onclick = () => showPicture(slide + 1);
  picture.tabIndex = 0;
  picture.setAttribute('role', 'button');
  picture.setAttribute('aria-label', 'Изменить масштаб скриншота');
  picture.onkeydown = event => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      picture.click();
    }
  };
  picture.onclick = event => {
    const box = picture.getBoundingClientRect();
    const scale = Math.min(box.width / 1650, box.height / 1470);
    if (!enlarged.classList.toggle('zoom')) return;
    const x = event.detail ? event.clientX - box.left - box.width / 2 : 0;
    const y = event.detail ? event.clientY - box.top - box.height / 2 : 0;
    enlarged.scrollLeft = x / scale + (1650 - enlarged.clientWidth) / 2;
    enlarged.scrollTop = y / scale + (1470 - enlarged.clientHeight) / 2;
  };

  let layout;
  let active = -1;
  let preview = 0;
  let previewAnimation;
  let previousSection;
  let animation;
  let wheelTarget;
  let frameTime;
  let resizeFrame;

  function pin(enabled) {
    if (enabled === story.classList.contains('pinned')) return;
    story.classList.toggle('pinned', enabled);
    if (enabled) {
      story.prepend(marker);
      stage.append(projector);
      projector.append(...frames);
      for (const frame of frames) frame.querySelector('img').loading = 'eager';
    } else {
      projector.remove();
      demo.before(marker);
      frames.forEach((frame, i) => chapters[i].append(frame));
      for (const el of [...chapters, ...frames, hero, hint, demo, story, signal, network, marker]) {
        el.removeAttribute('style');
        el.inert = false;
        el.classList.remove('visible', 'active');
      }
    }
    active = -1;
  }

  // Read geometry on layout changes only. Use stable viewport units on touch devices.
  function measure() {
    resizeFrame = null;
    const w = root.clientWidth;
    const small = mobile.matches;
    menu.hidden = !small;
    if (!small) toggleMenu(false);
    const previous = layout;
    pin(!reduced.matches && CSS.supports('height: 100svh') && innerHeight >= (small ? 665 : 580));
    if (projector.isConnected && (demo.scrollHeight > demo.clientHeight + 1 ||
        (small && $('.chapters').offsetHeight + $('.destination').offsetHeight + 145 > demo.clientHeight))) {
      pin(false);
    }
    const pinned = projector.isConnected;
    const h = pinned ? stage.clientHeight : innerHeight;
    const start = h * 1.48;
    const interval = h * 1.02;
    const end = start + (last + .43) * interval;
    if (pinned) {
      story.style.height = (end + h) + 'px';
      marker.style.top = start + 'px';
    }
    // offsetLeft/Top exclude the animated translation of the text column.
    const dest = $('.destination');
    const mobileTop = hero.offsetTop + hero.offsetHeight;
    const mobileRoom = hint.offsetTop - mobileTop;
    const introWidth = small
      ? Math.min(w * .86, Math.max(100, mobileRoom - 56) * 55 / 49)
      : Math.min(w * .46, h * .685, 870);
    const windowWidth = dest.offsetWidth || introWidth;
    const introX = small ? w / 2 : w / 2 + Math.min(w * .204, 405);
    const introY = small ? mobileTop + mobileRoom / 2 : h * .495;
    projector.style.width = windowWidth + 'px';
    projector.style.height = windowWidth * 49 / 55 + 'px';
    const top = el => el.getBoundingClientRect().top + scrollY;
    layout = {
      pinned, small, w, h, start, end, interval, introX, introY, introWidth, windowWidth,
      destX: demo.offsetLeft + dest.offsetLeft + dest.offsetWidth / 2,
      destY: demo.offsetTop + dest.offsetTop + dest.offsetHeight / 2,
      features: top(marker), install: top(guide), about: top(about), finish: top(finish),
      steps: steps.map(top), bottom: root.scrollHeight - innerHeight
    };
    if (previous?.pinned && pinned && scrollY < previous.end && previous.h !== h) {
      scrollTo(0, scrollY * h / previous.h);
    }
    render();
  }

  function updateChapter(position, emphasis) {
    const current = Math.round(position);
    if (current !== active) {
      active = current;
      count.textContent = number(active + 1);
      frames.forEach((frame, i) => {
        frame.classList.toggle('active', i === active);
        frame.inert = chapters[i].inert = i !== active;
      });
    }
    meter.style.setProperty('--progress', (1 + position) / frames.length);
    chapters.forEach((chapter, i) => {
      const distance = i - position;
      const t = smooth((Math.abs(distance) - .24) / .52);
      const frame = frames[i];
      const visible = t < 1;
      chapter.classList.toggle('visible', visible);
      frame.classList.toggle('visible', visible);
      if (frame.style.opacity) frame.style.removeProperty('opacity');
      if (!visible) return;
      const sign = Math.sign(distance);
      chapter.style.opacity = i === current ? 1 - t * .6 : 0;
      chapter.style.transform = 'translate3d(' + (sign * t * 44) + 'px,' + (sign * t * 14) + 'px,0)';
      // Reveal the next real screen across a moving seam, keeping the window fixed.
      const lift = emphasis * smooth(1 - Math.abs(distance) / .32);
      if (frame.childElementCount > 1) frame.style.setProperty('--lift', lift);
      frame.style.transform = t === 0 ? 'none' : 'translateX(' + (sign * t * 100) + '%)';
      frame.style.clipPath = t === 0 ? 'none' : sign < 0
        ? 'inset(0 0 0 ' + (t * 100) + '%)' : 'inset(0 ' + (t * 100) + '% 0 0)';
    });
  }

  function renderStory(y) {
    const { w, h, start, interval, introX, introY, introWidth, windowWidth, destX, destY, small } = layout;
    const intro = clamp(y / start);
    const approach = smooth(intro / .53);
    const settle = smooth((intro - .39) / .61);
    const progress = clamp((y - start) / (last * interval));
    const position = progress * last;
    const turn = Math.sin(position * Math.PI);
    const x = mix(mix(introX, w / 2, approach), destX, settle) - windowWidth / 2;
    const top = mix(mix(introY, h * .54, approach), destY, settle) - windowWidth * 49 / 110;
    const closeUp = small ? introWidth * 1.09 : Math.min(introWidth * 1.48, h * .94);
    const zoom = mix(mix(introWidth, closeUp, approach) / windowWidth, 1, settle);
    const tilt = (small ? 2 : 4) * (1 - approach);
    const yaw = (small ? 0 : -10) * (1 - approach) + turn * 2;
    const roll = (small ? 0 : -2.6) * (1 - approach);
    projector.style.transform = settle === 1 && Math.abs(turn) < .0001
      ? 'translate(' + Math.round(x) + 'px,' + Math.round(top) + 'px)'
      : 'translate3d(' + x + 'px,' + top + 'px,0) perspective(' + windowWidth * 1.95 +
        'px) scale(' + zoom + ') rotateX(' + tilt + 'deg) rotateY(' + yaw + 'deg) rotateZ(' + roll + 'deg)';
    const exit = smooth(intro / .31);
    hero.style.transform = small ? 'translateY(' + (-exit * 60) + 'px)'
      : 'translate(-' + (exit * 11) + '%, -50%)';
    hero.style.opacity = hint.style.opacity = 1 - exit;
    hero.inert = hint.inert = exit > .8;
    const enter = smooth((intro - .72) / .28);
    demo.style.opacity = enter;
    demo.style.transform = 'translateX(' + (-48 * (1 - enter)) + 'px)';
    demo.inert = enter < .5;

    // Move the signal points along their ellipses, in sync with both scroll directions.
    signal.style.opacity = 1 - enter * .62;
    network.style.transform = 'rotate(' + (-32 + 18 * approach - progress * 24) +
      'deg) scale(' + (1 + approach * .16 + progress * .07) + ')';
    const phase = intro * .8 + position * .7;
    const cos = Math.cos(phase);
    const sin = Math.sin(phase);
    for (const { node, x, y } of packets) {
      const dx = x * (cos - 1) - y * sin / .674;
      const dy = y * (cos - 1) + x * sin * .674;
      node.setAttribute('transform', 'translate(' + dx + ' ' + dy + ')');
    }
    if (preview && intro < .56) {
      updateChapter(preview, 0);
      // The selected preview dissolves back to Home before the first chapter.
      const blend = smooth((intro - .23) / .33);
      frames[0].classList.toggle('visible', blend > 0);
      frames[0].style.transform = 'none';
      frames[0].style.clipPath = 'none';
      frames[preview].style.opacity = 1 - blend;
    } else {
      updateChapter(position, enter);
    }
  }

  function browse(direction) {
    if (hint.inert || !layout.pinned) return;
    preview = (preview + direction + frames.length) % frames.length;
    previewCounter.textContent = number(preview + 1);
    previewAnimation?.cancel();
    renderStory(scrollY);
    previewAnimation = frames[preview].animate([
      { opacity: .35, transform: 'translateX(' + direction * 3 + '%)' },
      { opacity: 1, transform: 'none' }
    ], { duration: 420, easing: 'ease-out' });
  }
  $('.preview-nav .prev').onclick = () => browse(-1);
  $('.preview-nav .next').onclick = () => browse(1);

  function render() {
    const y = Math.max(0, scrollY);
    const { pinned, h, features, install, about: project, finish: cta, steps: points } = layout;
    header.classList.toggle('scrolled', y > (pinned ? h * .37 : 18));
    const section = [project, install, features].findIndex(top => y + h * .32 >= top);
    if (section !== previousSection) {
      links.forEach((link, i) => {
        if (2 - section === i) link.setAttribute('aria-current', 'location');
        else link.removeAttribute('aria-current');
      });
      previousSection = section;
    }
    if (pinned && (y <= install || active !== last)) renderStory(y);
    if (reduced.matches) return;
    if (y + h < install && !setup.style.transform) return;
    const cursor = y + h * .58;
    steps.forEach((step, i) => {
      step.classList.toggle('reached', cursor >= points[i]);
      step.style.setProperty('--fill', (smooth((cursor - points[i] + h * .1) / (h * .2)) * 100) + '%');
    });
    const unfold = smooth((y + h - install) / (h * .85));
    setup.style.transform = 'perspective(1200px) translateX(' + (-14 * (1 - unfold)) + '%) rotateY(' + (19 * (1 - unfold)) + 'deg)';
    const reveal = smooth((y + h - project) / (h * .64));
    aboutTitle.style.transform = 'translateX(' + (-40 * (1 - reveal)) + 'px)';
    const arrival = smooth((y + h - cta) / (layout.bottom + h - cta));
    finalSignal.style.transform = 'scale(' + (1.23 - arrival * .23) + ')';
    finalTitle.style.transform = 'scale(' + (.8 + arrival * .2) + ')';
  }

  // Ease discrete wheel notches only. Leave native touch, trackpad and zoom intact.
  function stopWheel() {
    wheelTarget = undefined;
    frameTime = 0;
  }
  function tick(time) {
    animation = null;
    if (wheelTarget !== undefined) {
      const dt = frameTime ? time - frameTime : 16;
      const gap = wheelTarget - scrollY;
      frameTime = time;
      if (Math.abs(gap) <= 6) {
        scrollTo(0, wheelTarget);
        stopWheel();
      } else {
        scrollTo(0, scrollY + gap * (1 - Math.exp(-Math.max(8, dt) / 100)));
        requestRender();
      }
    }
    render();
  }
  function requestRender() {
    if (!animation) animation = requestAnimationFrame(tick);
  }
  addEventListener('wheel', event => {
    if (dialog.open || reduced.matches || event.ctrlKey || event.shiftKey || event.altKey || event.metaKey ||
        event.deltaX || !event.cancelable || event.deltaMode === 2 || (!event.deltaMode && Math.abs(event.deltaY) < 70)) {
      stopWheel();
      return;
    }
    event.preventDefault();
    const delta = event.deltaY * (event.deltaMode ? 30 : 1);
    const origin = wheelTarget !== undefined && (wheelTarget - scrollY) * delta > 0 ? wheelTarget : scrollY;
    wheelTarget = Math.min(layout.bottom, Math.max(0, origin + delta));
    requestRender();
  }, { passive: false });
  for (const type of ['pointerdown', 'touchstart', 'hashchange']) addEventListener(type, stopWheel, { passive: true });

  function navigate(direction) {
    stopWheel();
    const next = active + direction;
    if (next > last) return $('#install').scrollIntoView({ behavior: 'smooth' });
    scrollTo({ top: next < 0 ? 0 : layout.start + next * layout.interval, behavior: 'smooth' });
  }
  $('.controls .prev').onclick = () => navigate(-1);
  $('.controls .next').onclick = () => navigate(1);
  addEventListener('keydown', event => {
    stopWheel();
    if (event.key === 'Escape' && nav.classList.contains('open')) {
      toggleMenu(false);
      menu.focus();
    }
    if (event.altKey || event.metaKey || event.ctrlKey || !['ArrowLeft', 'ArrowRight'].includes(event.key)) return;
    const direction = event.key === 'ArrowLeft' ? -1 : 1;
    if (dialog.open && !enlarged.classList.contains('zoom')) showPicture(slide + direction);
    else if (!dialog.open && layout.pinned && !hint.inert) browse(direction);
    else if (!dialog.open && layout.pinned && !demo.inert && scrollY <= layout.end) navigate(direction);
  });
  let touch;
  projector.addEventListener('touchstart', event => {
    touch = event.touches.length === 1 ? event.touches[0] : null;
  }, { passive: true });
  projector.addEventListener('touchend', event => {
    if (!touch || (demo.inert && hint.inert)) return;
    const dx = event.changedTouches[0].clientX - touch.clientX;
    const dy = event.changedTouches[0].clientY - touch.clientY;
    if (Math.abs(dx) > Math.max(48, 2 * Math.abs(dy))) {
      if (demo.inert) browse(-Math.sign(dx));
      else navigate(-Math.sign(dx));
    }
    touch = null;
  });

  function resize() {
    if (!resizeFrame) resizeFrame = requestAnimationFrame(measure);
  }
  addEventListener('scroll', requestRender, { passive: true });
  addEventListener('resize', resize);
  addEventListener('pageshow', resize);
  reduced.addEventListener('change', () => {
    stopWheel();
    for (const el of [setup, aboutTitle, finalTitle, finalSignal, ...steps]) {
      el.removeAttribute('style');
      el.classList.remove('reached');
    }
    measure();
    if (location.hash) document.getElementById(location.hash.slice(1))?.scrollIntoView();
  });
  measure();
  document.fonts.ready.then(resize);
})();

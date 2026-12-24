// Программа, которую окно MixPilot добавляет в страницу пульта. Говорит окну, когда пульт на странице
// живой, и отдаёт ему клавиши урока.
(() => {
  // окно слушает на Windows через WebView2, на Mac — через WebKit
  const listener = window.chrome?.webview ?? window.webkit?.messageHandlers?.mixpilot;
  const say = (line) => listener?.postMessage(line);
  if (window.top !== window) return;

  // Пробел, PageUp и PageDown — это урок, где бы ни была клавиатура. Остальные клавиши пульта — его.
  const lesson = { Space: 'space', PageUp: 'step-back', PageDown: 'step-next' };
  const typing = () => {
    const at = document.activeElement;
    if (!at) return false;
    if (at.isContentEditable || at.tagName === 'TEXTAREA') return true;
    return at.tagName === 'INPUT' && !/^(button|checkbox|radio|range|submit|reset)$/i.test(at.type);
  };
  for (const kind of ['keydown', 'keypress', 'keyup']) {
    window.addEventListener(
      kind,
      (event) => {
        const line = lesson[event.code];
        if (!line || event.ctrlKey || event.altKey || event.metaKey || typing()) return;
        event.preventDefault();
        event.stopImmediatePropagation();
        if (kind === 'keydown' && !event.repeat) say(line);
      },
      true,
    );
  }

  // WebKit на Mac обводит дугу мимо области обрезки, если кроме дуги в пути ничего нет: кольцо вокруг
  // точки эквалайзера вылезало за график и оставляло след. Дуга, у которой поставлено начало,
  // обрезается, а рисунок тот же: черту к своему началу arc проводит и сам.
  if (window.webkit) {
    const { arc } = CanvasRenderingContext2D.prototype;
    CanvasRenderingContext2D.prototype.arc = function (x, y, radius, from, ...rest) {
      this.lineTo(x + radius * Math.cos(from), y + radius * Math.sin(from));
      arc.call(this, x, y, radius, from, ...rest);
    };
  }

  // Интерфейс Ui24R, пока не соединился, показывает пульт таким, каким он был при съёмке. Живой он,
  // когда соединился и получил первые сообщения. У своего пульта MixPilot этого нет: ему хватает
  // загрузки.
  const alive = () => {
    if (document.readyState !== 'complete') return false;
    if (typeof isSocketConnected !== 'function') return true;
    return isSocketConnected() && (typeof msgCount === 'undefined' || msgCount > 0);
  };
  const watch = setInterval(() => {
    if (!alive()) return;
    clearInterval(watch);
    // пусть нарисуется то, что пришло
    setTimeout(() => say('ready'), 120);
  }, 50);
})();

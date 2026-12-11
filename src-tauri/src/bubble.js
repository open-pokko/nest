// A small note in the corner of the page, telling the user what is going on and what is left to do.
// "Étape suivante" lets them move on when the app didn't notice a step was done.
(step, title, text) => {
  let box = document.getElementById("pokko-help");
  if (box?.dataset.step === step && box.dataset.title === title) return true;
  box?.remove();
  const make = (tag, style, content) => {
    const element = document.createElement(tag);
    element.style.cssText = style;
    if (content) element.textContent = content;
    return element;
  };
  box = make("div", "position:fixed;left:16px;bottom:16px;z-index:2147483647;max-width:330px;padding:16px 18px;border-radius:18px;background:#221A17;color:#F8ECE2;border:3px solid #FF7A59;font:15px/1.45 system-ui,sans-serif;box-shadow:0 8px 30px rgba(0,0,0,.45)");
  box.id = "pokko-help";
  box.dataset.step = step;
  box.dataset.title = title;
  const button = make("button", "margin-top:10px;padding:7px 14px;border:0;border-radius:99px;background:#FF7A59;color:#2B1D16;font:600 14px system-ui,sans-serif;cursor:pointer", "C’est fait, étape suivante");
  button.type = "button";
  button.addEventListener("click", () => (box.dataset.next = step));
  box.append(make("div", "font-weight:700;margin-bottom:4px", title), make("div", "", text), button);
  document.documentElement.append(box);
  return true;
}

(() => {
  // All credential values stay in the school page and its native password manager.
  if (location.origin !== 'https://id.fudan.edu.cn' || window.top !== window) return;
  const visible = el => el.getClientRects().length > 0 && !el.disabled;
  const forms = [...document.forms].filter(form => {
    const password = form.querySelector('input[type="password"]');
    return password && visible(password) && password.matches(':-webkit-autofill');
  });
  if (forms.length !== 1) return;
  const form = forms[0];
  if (new URL(form.action || location.href, location.href).origin !== location.origin ||
      form.method.toLowerCase() !== 'post') return;
  const fields = [...form.querySelectorAll('input:not([type="hidden"])')].filter(visible);
  const account = fields.filter(el => ['text','email','tel'].includes(el.type));
  if (account.length !== 1 || !account[0].matches(':-webkit-autofill')) return;
  if (fields.some(el => el.autocomplete === 'one-time-code') ||
      [...form.querySelectorAll('[role="alert"],iframe,[id*="captcha" i],[class*="captcha" i]')].some(visible)) return;
  const buttons = [...form.querySelectorAll('button,input[type="submit"]')].filter(el =>
    visible(el) && el.type === 'submit' && /^(登录|signin|login)$/i.test((el.textContent || el.value || '').replace(/\s+/g,'')));
  if (buttons.length !== 1 || (buttons[0].hasAttribute('formaction') && new URL(buttons[0].formAction).origin !== location.origin)) return;
  if (!form.checkValidity()) return;
  const key = 'xmission.remembered-signin';
  const attempt = '__XM_ATTEMPT__';
  if (sessionStorage.getItem(key) === attempt) return;
  sessionStorage.setItem(key, attempt);
  buttons[0].click();
})();

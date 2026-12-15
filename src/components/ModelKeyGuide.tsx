import { useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { activeTheme } from '../themes';
import { JrpgButton } from './JrpgButton';
import './ModelKeyGuide.css';

function keyConsole(baseUrl: string) {
  try {
    const origin = new URL(baseUrl).origin;
    if (origin === 'https://api.moonshot.cn') return { id: 'kimi-cn', name: 'Kimi' };
    if (origin === 'https://api.deepseek.com') return { id: 'deepseek', name: 'DeepSeek' };
  } catch { /* The address can be incomplete while the user is typing. */ }
  return null;
}

export function ModelKeyGuide({ baseUrl, onboarding = false }: { baseUrl: string; onboarding?: boolean }) {
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const [error, setError] = useState('');
  const provider = keyConsole(baseUrl);
  const { colors, font, radius, panelBg } = activeTheme;
  const show = () => { setError(''); dialog.current?.showModal(); };
  return <>
    {onboarding
      ? <button type="button" onClick={show}>教程</button>
      : <JrpgButton variant="ghost" onClick={show}>教程</JrpgButton>}
    <dialog className="xm-model-guide" ref={dialog} aria-labelledby={titleId}
      style={{ color: colors.text, background: panelBg || colors.panel, borderColor: colors.border, borderRadius: radius, fontFamily: font.body }}>
      <h2 id={titleId} style={{fontFamily: font.display, color: colors.text}}>给狐狸接上 AI</h2>
      <p>API Key 是模型服务商发给你的钥匙。狐狸用它回答问题、拆解任务，调用费用按你在服务商的账户计。</p>
      <ol>
        <li>登录你使用的模型开放平台，在「API 密钥」中创建一把钥匙，复制到这里的 API Key 一栏。</li>
        <li>{provider?.id === 'deepseek' ? '第一次使用推荐 DeepSeek。接口地址可以沿用当前值，模型可选 deepseek-flash。' : '在同一平台找到接口地址和模型名称，一并填入。'}</li>
        <li>点「保存并测试」。看到验证成功后，可以试着让狐狸把一件作业拆成几步。</li>
      </ol>
      {error && <p role="alert">{error}</p>}
      <div className="xm-model-guide-actions">
        {provider && <JrpgButton variant="ghost" onClick={() => { void invoke('open_model_key_console', {provider: provider.id}).catch(() => setError('未能打开浏览器。请在模型服务商的开放平台进入 API 密钥页面。')); }}>打开 {provider.name} 开放平台</JrpgButton>}
        <JrpgButton onClick={() => dialog.current?.close()}>回去填写</JrpgButton>
      </div>
    </dialog>
  </>;
}

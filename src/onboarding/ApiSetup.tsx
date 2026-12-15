import { useEffect, useState } from 'react';
import { ModelKeyGuide } from '../components/ModelKeyGuide';
import { getLlmConfig, setLlmConfig, testLlmConnection, previewSetupModels } from '../api/llm';
export function ApiSetup({ onContinue }: { onContinue: () => void }) {
  const [base, setBase] = useState(''); const [model, setModel] = useState(''); const [key, setKey] = useState('');
  const [hasKey, setHasKey] = useState(false); const [busy, setBusy] = useState(false); const [error, setError] = useState('');
  const [verified, setVerified] = useState(''); const [models, setModels] = useState<string[]>([]);
  useEffect(() => { let alive = true; void getLlmConfig().then(c => { if (alive) { setBase(c.baseUrl); setModel(c.model); setHasKey(c.hasKey); } }).catch(e => { if (alive) setError(String(e)); }); return () => { alive = false; }; }, []);
  const changed = () => { setVerified(''); setError(''); };
  async function saveAndCheck(scan = false) {
    if (busy) return; setBusy(true); setError(''); setVerified('');
    try {
      if (scan) {
        const items = await previewSetupModels(base.trim(), key.trim());
        setModels(items.map(item => item.id));
        if (!items.some(item => item.id === model)) setModel(items[0]?.id ?? '');
      } else {
        await setLlmConfig(base.trim(), model.trim(), key.trim());
        setKey('');
        setHasKey(true);
        setVerified(await testLlmConnection());
      }
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  }
  return <div className="inn-setup-card"><div className="xm-model-guide-heading"><h2>给狐狸接上 AI</h2><ModelKeyGuide baseUrl={base} onboarding/></div><p>连好后，可以找狐狸商量怎么做完手上的事。</p>
    <form onSubmit={e => { e.preventDefault(); void saveAndCheck(); }}>
      <label>API 地址<input disabled={busy} required type="url" value={base} onChange={e => { setBase(e.target.value); setModels([]); changed(); }} placeholder="https://你的服务地址/v1" /></label>
      <label>API Key<input disabled={busy} type="password" autoComplete="off" value={key} onChange={e => { setKey(e.target.value); changed(); }} placeholder={hasKey ? '已保存，留空保留原密钥' : '粘贴服务商提供的密钥'} required={!hasKey} /></label>
      <label>模型<input disabled={busy} required list="inn-models" value={model} onChange={e => { setModel(e.target.value); changed(); }} placeholder="服务商的模型名称" /><datalist id="inn-models">{models.map(m => <option key={m} value={m} />)}</datalist></label>
      <div className="inn-row"><button type="button" disabled={busy || !base || (!key && !hasKey)} onClick={() => void saveAndCheck(true)}>读取模型列表</button><button className="inn-primary" disabled={busy} type="submit">{busy ? '正在连接…' : '保存并测试'}</button></div>
    </form>
    {error && <p role="alert" className="inn-error">{error}</p>}{verified && <p role="status" className="inn-success">连接已验证 · {verified}</p>}
    <p className="inn-note">密钥保存在系统钥匙串。没有 API Key 也可以先手动记录任务，之后到设置补上。</p>
    <div className="inn-row"><button onClick={onContinue} disabled={busy}>稍后配置</button>{verified && <button className="inn-primary" onClick={onContinue}>继续</button>}</div>
  </div>;
}

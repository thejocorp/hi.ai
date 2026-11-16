// Speak into a prompt box (S70): the page records the microphone as 16 kHz mono WAV and hi.ai turns it into text on
// this computer, or Hex does when the person has it. Speak, or hold F8 for the box last used. The text lands in the
// box to edit and is never sent by itself. One call per box: hiVoice(button, box, status line).
(() => {
  let voice = { available: false }, recording = false, rec = null, stopAfter = false, current = null;
  const STOP_ICON = '<svg viewBox="0 0 16 16" width="16" height="16" fill="currentColor" aria-hidden="true"><rect x="4" y="4" width="8" height="8" rx="1.5"/></svg>';
  const MIC_ICON = '<svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="6" y="1.5" width="4" height="8" rx="2"/><path d="M3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2.5M5.5 14.5h5"/></svg>';
  const info = fetch('/voice.json').then(r => r.json()).then(d => (voice = d)).catch(() => voice);
  const say = (ui, t, err) => { ui.msg.className = err ? 'sub err' : 'sub'; ui.msg.textContent = t; };
  const json = (u, b) => fetch(u, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b || {}) });
  function addText(ui, t) { t = (t || '').trim(); if (!t) { say(ui, 'Nothing heard. Try again closer to the microphone.'); return; } ui.box.value = (ui.box.value.trim() ? ui.box.value.trim() + ' ' : '') + t; ui.box.dispatchEvent(new Event('input', { bubbles: true })); const n = t.split(/\s+/).length; say(ui, 'Heard ' + n + (n === 1 ? ' word' : ' words') + '. Edit them if needed.'); }
  // shortcut: ScriptProcessorNode is deprecated but needs no worklet file; move to an AudioWorklet when browsers drop it
  async function micOn() {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
    const ctx = new AudioContext({ sampleRate: 16000 }), node = ctx.createScriptProcessor(4096, 1, 1), chunks = [];
    node.onaudioprocess = e => chunks.push(new Float32Array(e.inputBuffer.getChannelData(0)));
    ctx.createMediaStreamSource(stream).connect(node); node.connect(ctx.destination);
    rec = { stream, ctx, node, chunks };
  }
  async function micOff() {
    const { stream, ctx, node, chunks } = rec; rec = null;
    node.disconnect(); stream.getTracks().forEach(t => t.stop()); await ctx.close();
    return wav(chunks, 16000);
  }
  // a page over plain http (the phone through the mesh network) gets no microphone: the phone's own recorder makes
  // the clip, and the page turns it into the same 16 kHz mono WAV
  const noMic = !window.isSecureContext || !(navigator.mediaDevices && navigator.mediaDevices.getUserMedia);
  const canUse = (d, readyOnly) => !!d.available && (!readyOnly || (noMic ? !!d.ready : (!!d.ready || d.engine === 'hex')));
  async function fromRecorder() {
    const f = await new Promise(res => {
      const i = document.createElement('input'); i.type = 'file'; i.accept = 'audio/*'; i.setAttribute('capture', '');
      i.onchange = () => res(i.files[0] || null); i.oncancel = () => res(null); i.click();
    });
    if (!f) return null;
    const ctx = new AudioContext(), src = await ctx.decodeAudioData(await f.arrayBuffer()).catch(() => null); ctx.close();
    if (!src) throw new Error('This browser cannot read that recording. Record again with another recorder app.');
    // one channel at 16 kHz: the offline context mixes down and resamples
    const off = new OfflineAudioContext(1, Math.ceil(src.duration * 16000), 16000), n = off.createBufferSource();
    n.buffer = src; n.connect(off.destination); n.start();
    return wav([(await off.startRendering()).getChannelData(0)], 16000);
  }
  // 16-bit mono PCM in a WAV header, what the speech engine reads
  function wav(chunks, rate) {
    const n = chunks.reduce((a, c) => a + c.length, 0), v = new DataView(new ArrayBuffer(44 + n * 2));
    const s = (o, t) => { for (let i = 0; i < t.length; i++) v.setUint8(o + i, t.charCodeAt(i)); };
    s(0, 'RIFF'); v.setUint32(4, 36 + n * 2, true); s(8, 'WAVE'); s(12, 'fmt '); v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
    v.setUint32(24, rate, true); v.setUint32(28, rate * 2, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true); s(36, 'data'); v.setUint32(40, n * 2, true);
    let o = 44; for (const c of chunks) for (const x of c) { v.setInt16(o, Math.max(-1, Math.min(1, x)) * 0x7fff, true); o += 2; }
    return new Blob([v.buffer], { type: 'audio/wav' });
  }
  // nothing downloads from here: the person picks an engine under Setup, Voice, where each one shows its size first
  async function ready(ui) {
    if (voice.ready) return true;
    say(ui, 'Pick how speech becomes text first, under Setup, Voice.');
    if (await hiaiAsk('No voice engine is set up yet. Open Setup to pick one? Each option shows its download size and memory use first.', {yes: 'Open Setup', no: 'Not now'})) location.href = '/setup#voice';
    return false;
  }
  async function speak(ui) {
    const b = ui.b;
    if (b.disabled) return;
    b.disabled = true; current = ui;
    try {
      if (noMic) {
        // Hex listens at the computer, so here only the built-in engine can write the text
        if (!voice.ready) throw new Error('This page cannot use the microphone here. Pick the built-in speech engine on Setup at the computer; then Speak opens your recorder.');
        say(ui, 'Record, then come back here.');
        const w = await fromRecorder();
        if (!w) say(ui, 'Nothing recorded.');
        else {
          say(ui, 'Writing down what you said.');
          const r = await fetch('/voice/text', { method: 'POST', headers: { 'Content-Type': 'audio/wav' }, body: w }), d = await r.json().catch(() => ({}));
          if (!r.ok) throw new Error(d.error || 'The speech engine failed.');
          addText(ui, d.text);
        }
      } else if (voice.engine === 'hex') {
        say(ui, recording ? 'Writing down what you said.' : 'Opening the microphone.');
        const r = await json(recording ? '/voice/stop' : '/voice/start'), d = await r.json();
        if (!r.ok) { recording = false; throw new Error(d.error || 'The dictation failed.'); }
        if (recording) { recording = false; addText(ui, d.text); } else { recording = true; say(ui, 'Recording. Speak, then press Stop.'); }
      } else if (!recording) {
        if (await ready(ui)) { await micOn(); recording = true; say(ui, 'Recording. Speak, then press Stop or let go of F8.'); }
      } else {
        recording = false; say(ui, 'Writing down what you said.');
        const r = await fetch('/voice/text', { method: 'POST', headers: { 'Content-Type': 'audio/wav' }, body: await micOff() });
        const d = await r.json().catch(() => ({}));
        if (!r.ok) throw new Error(d.error || 'The speech engine failed.');
        addText(ui, d.text);
      }
    } catch (err) { recording = false; if (rec) await micOff().catch(() => {}); say(ui, err.message, true); }
    b.innerHTML = recording ? STOP_ICON : ui.idleHtml;
    b.setAttribute('aria-label', recording ? 'Stop recording' : ui.idleLabel);
    b.title = recording ? 'Stop recording' : ui.idleTitle;
    b.classList.toggle('rec', recording); b.disabled = false;
    const stopNow = stopAfter && recording;
    stopAfter = false;
    if (stopNow) speak(ui);
  }
  window.hiVoice = (b, box, msg, opts = {}) => {
    // every Speak button is the microphone icon, with the name in its label and tooltip
    if (!b.querySelector('svg')) b.innerHTML = MIC_ICON;
    b.classList.add('mic'); b.setAttribute('aria-label', 'Speak');
    const ui = { b, box, msg, idleHtml: b.innerHTML, idleLabel: 'Speak', readyOnly: !!opts.readyOnly };
    info.then(d => { b.hidden = !canUse(d, ui.readyOnly); });
    b.title = ui.idleTitle = noMic ? 'Opens your recorder. The text lands in the box; nothing is sent until you send it.' : 'Speak, or hold F8. The text lands in the box; nothing is sent until you send it.';
    b.onclick = () => speak(ui);
    box.addEventListener('focus', () => { if (!recording) current = ui; });
    current = current || ui;
  };
  // hold F8 to talk; a release while the microphone still opens stops right after it opened
  document.addEventListener('keydown', e => { if (e.key === 'F8' && !e.repeat && current && !current.b.hidden && !current.b.closest('[hidden]') && canUse(voice, current.readyOnly) && !recording) { e.preventDefault(); stopAfter = false; speak(current); } });
  document.addEventListener('keyup', e => { if (e.key !== 'F8' || !current || current.b.hidden || current.b.closest('[hidden]') || !canUse(voice, current.readyOnly)) return; e.preventDefault(); if (recording && !current.b.disabled) speak(current); else if (current.b.disabled) stopAfter = true; });
})();

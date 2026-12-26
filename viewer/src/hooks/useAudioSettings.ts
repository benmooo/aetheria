import { useCallback, useEffect, useRef, useState } from 'react';
import { AudioCueSynth } from '../engine/audioCues';
import { type PresenterBackend, type PresenterPreference } from '../engine/presenter';
import { SaveStore } from '../engine/saveStore';

export function useAudioSettings() {
  const saveStoreRef = useRef<SaveStore>(new SaveStore());
  const initialSave = saveStoreRef.current.load();

  const [muted, setMuted] = useState(initialSave.settings.muted);
  const [presenterPreference, setPresenterPreference] = useState<PresenterPreference>(
    initialSave.settings.presenter_preference,
  );
  const [activeBackend, setActiveBackend] = useState<PresenterBackend>('cpu');
  const [activeBackendBadge, setActiveBackendBadge] = useState<string>('Tier-1 CPU');
  const [shakeAmp, setShakeAmp] = useState(0);

  const audioRef = useRef<AudioCueSynth>(new AudioCueSynth());
  const shakeRef = useRef<number>(0);

  useEffect(() => {
    const s = saveStoreRef.current.load().settings;
    audioRef.current.setBusGain('master', s.master_gain);
    audioRef.current.setBusGain('bgm', s.bgm_gain);
    audioRef.current.setBusGain('sfx', s.sfx_gain);
    audioRef.current.setBusGain('ui', s.ui_gain);
  }, []);

  useEffect(() => {
    audioRef.current.setMuted(muted);
    saveStoreRef.current.updateSettings({ muted });
  }, [muted]);

  useEffect(() => {
    saveStoreRef.current.updateSettings({ presenter_preference: presenterPreference });
  }, [presenterPreference]);

  const handleBackendChange = useCallback((backend: PresenterBackend, badge: string) => {
    setActiveBackend(backend);
    setActiveBackendBadge(badge);
  }, []);

  return {
    muted,
    setMuted,
    presenterPreference,
    setPresenterPreference,
    activeBackend,
    activeBackendBadge,
    handleBackendChange,
    shakeAmp,
    setShakeAmp,
    audioRef,
    shakeRef,
  };
}

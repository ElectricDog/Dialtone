// The capture client and its COM apartment are owned by this worker alone.
use tokio::sync::watch;
use windows::Win32::{
    Media::{Audio::*, Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT},
    System::Com::*,
};
pub type Meter = watch::Receiver<[f32; 32]>;
pub fn start() -> anyhow::Result<Meter> {
    let (tx, rx) = watch::channel([0.; 32]);
    std::thread::Builder::new()
        .name("Output meter".into())
        .spawn(move || unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
                let _ = capture(tx);
                CoUninitialize();
            }
        })?;
    Ok(rx)
}
fn capture(tx: watch::Sender<[f32; 32]>) -> anyhow::Result<()> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let c: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let f = c.GetMixFormat()?;
        let fmt = *f;
        let float = fmt.wFormatTag == 3
            || fmt.wFormatTag == 65534 && fmt.cbSize >= 22 && {
                let guid = (*(f.cast::<WAVEFORMATEXTENSIBLE>())).SubFormat;
                guid == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
            };
        let init = c.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            1000000,
            0,
            f,
            None,
        );
        CoTaskMemFree(Some(f.cast()));
        init?;
        anyhow::ensure!(
            float && fmt.wBitsPerSample == 32 && fmt.nBlockAlign >= 4,
            "Unsupported mix format"
        );
        let mic: IAudioCaptureClient = c.GetService()?;
        let mut buf = std::collections::VecDeque::with_capacity(2048);
        let mut levels = [0f32; 32];
        c.Start()?;
        while !tx.is_closed() {
            let mut fresh = false;
            while mic.GetNextPacketSize()? > 0 && !tx.is_closed() {
                let (mut p, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                mic.GetBuffer(&mut p, &mut frames, &mut flags, None, None)?;
                for i in 0..frames as usize {
                    // The endpoint supplies interleaved frames. Use the first channel.
                    let sample = if p.is_null() || flags & 2 != 0 {
                        0.
                    } else {
                        p.add(i * fmt.nBlockAlign as usize)
                            .cast::<f32>()
                            .read_unaligned()
                    };
                    if buf.len() == 2048 {
                        buf.pop_front();
                    }
                    buf.push_back(sample);
                }
                mic.ReleaseBuffer(frames)?;
                fresh = true;
            }
            if !fresh {
                buf.clear()
            }
            let bands = dialtone::music::spectrum(buf.make_contiguous(), fmt.nSamplesPerSec);
            for (a, b) in levels.iter_mut().zip(bands) {
                *a = (*a * 0.78).max(b)
            }
            tx.send_replace(levels);
            std::thread::sleep(std::time::Duration::from_millis(38));
        }
        c.Stop()?;
    }
    Ok(())
}

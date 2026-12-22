/**
 * Low-latency mirror transport for Electron output windows.
 *
 * The old mirror path encoded a JPEG in the control window, copied it through
 * IPC and decoded it again in every display. That adds variable encode/decode
 * latency and a queue on slow display renderers. Here the control window
 * captures its existing broadcast canvas as a MediaStream video track and
 * sends it directly to each display window with WebRTC. The receiver decodes
 * into a normal muted <video>, so displays always converge on the live edge.
 *
 * Signaling uses a same-origin BroadcastChannel (already used elsewhere for
 * app messages); media flows peer-to-peer over Chromium's WebRTC stack.
 */

export const PROGRAM_MIRROR_CHANNEL = 'live_psalms_program_mirror_v1';
export const PROGRAM_MIRROR_FPS = 30;
const MAX_SEND_WIDTH = 1280;

type MirrorSignal =
  | { type: 'request'; clientId: string }
  | { type: 'offer'; clientId: string; sdp: RTCSessionDescriptionInit }
  | { type: 'answer'; clientId: string; sdp: RTCSessionDescriptionInit }
  | { type: 'host-ice'; clientId: string; candidate: RTCIceCandidateInit }
  | { type: 'client-ice'; clientId: string; candidate: RTCIceCandidateInit }
  | { type: 'bye'; clientId: string }
  | { type: 'host-stop' };

interface HostPeer {
  pc: RTCPeerConnection;
  pendingCandidates: RTCIceCandidateInit[];
}

export interface ProgramMirrorHostOptions {
  getCanvas: () => HTMLCanvasElement | null;
  fps?: number;
}

function post(channel: BroadcastChannel, message: MirrorSignal) {
  try {
    channel.postMessage(message);
  } catch {
    /* window is shutting down */
  }
}

export class ProgramMirrorHost {
  private channel: BroadcastChannel | null = null;
  private peers = new Map<string, HostPeer>();
  private stream: MediaStream | null = null;
  private streamCanvas: HTMLCanvasElement | null = null;
  private options: ProgramMirrorHostOptions | null = null;
  private fps = PROGRAM_MIRROR_FPS;

  start(options: ProgramMirrorHostOptions) {
    this.stop();
    if (typeof BroadcastChannel === 'undefined' || typeof RTCPeerConnection === 'undefined') return;
    this.options = options;
    this.fps = options.fps || PROGRAM_MIRROR_FPS;
    this.channel = new BroadcastChannel(PROGRAM_MIRROR_CHANNEL);
    this.channel.onmessage = event => {
      void this.handleMessage(event.data);
    };
  }

  stop() {
    if (this.channel) post(this.channel, { type: 'host-stop' });
    for (const clientId of [...this.peers.keys()]) this.closePeer(clientId);
    this.channel?.close();
    this.channel = null;
    this.options = null;
    this.stream?.getTracks().forEach(track => track.stop());
    this.stream = null;
    this.streamCanvas = null;
  }

  private ensureStream(): MediaStream | null {
    const canvas = this.options?.getCanvas();
    if (!canvas) return null;
    if (this.stream && this.streamCanvas === canvas) return this.stream;

    const previous = this.stream;
    const next = canvas.captureStream(this.fps);
    const track = next.getVideoTracks()[0];
    if (!track) return null;
    track.contentHint = 'motion';
    this.stream = next;
    this.streamCanvas = canvas;

    // The broadcast canvas can be remounted; swap the live track on existing
    // peer connections instead of asking every display to reconnect.
    for (const peer of this.peers.values()) {
      const sender = peer.pc.getSenders().find(item => item.track?.kind === 'video' || item.track === previous?.getVideoTracks()[0]);
      if (sender) void sender.replaceTrack(track).catch(() => {});
    }
    previous?.getTracks().forEach(item => item.stop());
    return next;
  }

  private async handleMessage(message: MirrorSignal) {
    if (!message || typeof message !== 'object' || !this.channel) return;
    if (message.type === 'request' && typeof message.clientId === 'string') {
      await this.createOffer(message.clientId);
      return;
    }
    if (message.type === 'bye' && typeof message.clientId === 'string') {
      this.closePeer(message.clientId);
      return;
    }
    if (message.type === 'host-stop') return;
    const peer = typeof message.clientId === 'string' ? this.peers.get(message.clientId) : null;
    if (!peer) return;
    try {
      if (message.type === 'answer') {
        await peer.pc.setRemoteDescription(message.sdp);
        for (const candidate of peer.pendingCandidates.splice(0)) {
          await peer.pc.addIceCandidate(candidate).catch(() => {});
        }
      } else if (message.type === 'client-ice') {
        if (peer.pc.remoteDescription) await peer.pc.addIceCandidate(message.candidate).catch(() => {});
        else peer.pendingCandidates.push(message.candidate);
      }
    } catch {
      /* a failed negotiation is retried by the receiver */
    }
  }

  private async createOffer(clientId: string) {
    if (!this.channel) return;
    this.closePeer(clientId);
    const stream = this.ensureStream();
    const track = stream?.getVideoTracks()[0];
    if (!stream || !track) return;

    const pc = new RTCPeerConnection({ iceServers: [] });
    this.peers.set(clientId, { pc, pendingCandidates: [] });
    pc.onicecandidate = event => {
      if (!event.candidate || !this.channel) return;
      post(this.channel, {
        type: 'host-ice',
        clientId,
        candidate: event.candidate.toJSON()
      });
    };
    pc.onconnectionstatechange = () => {
      if (pc.connectionState === 'failed' || pc.connectionState === 'closed') {
        if (this.peers.get(clientId)?.pc === pc) this.closePeer(clientId);
      }
    };

    const sender = pc.addTrack(track, stream);
    try {
      const offer = await pc.createOffer();
      await pc.setLocalDescription(offer);
      const parameters = sender.getParameters();
      if (!parameters.encodings || parameters.encodings.length === 0) parameters.encodings = [{}];
      parameters.degradationPreference = 'maintain-framerate';
      parameters.encodings[0].maxFramerate = this.fps;
      parameters.encodings[0].maxBitrate = 4_000_000;
      const canvas = this.streamCanvas;
      if (canvas && canvas.width > MAX_SEND_WIDTH) {
        parameters.encodings[0].scaleResolutionDownBy = canvas.width / MAX_SEND_WIDTH;
      }
      await sender.setParameters(parameters).catch(() => {});
      if (this.channel && this.peers.get(clientId)?.pc === pc) {
        post(this.channel, {
          type: 'offer',
          clientId,
          sdp: pc.localDescription?.toJSON() || { type: 'offer', sdp: pc.localDescription?.sdp }
        });
      }
    } catch {
      this.closePeer(clientId);
    }
  }

  private closePeer(clientId: string) {
    const peer = this.peers.get(clientId);
    if (!peer) return;
    this.peers.delete(clientId);
    peer.pc.onicecandidate = null;
    peer.pc.onconnectionstatechange = null;
    try {
      peer.pc.close();
    } catch {
      /* already closed */
    }
  }
}

/**
 * Receiver for an Electron/libview output window. Subscribes to `video` and
 * reports waiting/live/error state; reconnects automatically if the control
 * window reloads or the peer drops.
 */
export function connectProgramMirrorReceiver(
  video: HTMLVideoElement,
  onStatus: (status: 'waiting' | 'live' | 'error') => void
): () => void {
  if (typeof BroadcastChannel === 'undefined' || typeof RTCPeerConnection === 'undefined') {
    onStatus('error');
    return () => {};
  }
  const channel = new BroadcastChannel(PROGRAM_MIRROR_CHANNEL);
  const clientId = `mirror-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
  let stopped = false;
  let pc: RTCPeerConnection | null = null;
  let retryTimer: number | null = null;
  let connected = false;
  let pendingCandidates: RTCIceCandidateInit[] = [];

  const clearRetry = () => {
    if (retryTimer !== null) window.clearTimeout(retryTimer);
    retryTimer = null;
  };
  const closePeer = () => {
    if (pc) {
      pc.onicecandidate = null;
      pc.ontrack = null;
      pc.onconnectionstatechange = null;
      try {
        pc.close();
      } catch {
        /* already closed */
      }
    }
    pc = null;
    pendingCandidates = [];
    video.srcObject = null;
  };
  const scheduleRetry = (delay = 1800) => {
    if (stopped || retryTimer !== null) return;
    retryTimer = window.setTimeout(() => {
      retryTimer = null;
      if (stopped || connected) return;
      closePeer();
      startPeer();
    }, delay);
  };
  const startPeer = () => {
    if (stopped) return;
    connected = false;
    onStatus('waiting');
    const peer = new RTCPeerConnection({ iceServers: [] });
    pc = peer;
    peer.onicecandidate = event => {
      if (!event.candidate) return;
      post(channel, {
        type: 'client-ice',
        clientId,
        candidate: event.candidate.toJSON()
      });
    };
    peer.ontrack = event => {
      if (peer !== pc || stopped) return;
      const [stream] = event.streams;
      video.srcObject = stream || new MediaStream([event.track]);
      onStatus('live');
    };
    peer.onconnectionstatechange = () => {
      if (peer !== pc || stopped) return;
      if (peer.connectionState === 'connected') {
        connected = true;
        clearRetry();
        onStatus('live');
      } else if (peer.connectionState === 'failed' || peer.connectionState === 'disconnected') {
        connected = false;
        onStatus('waiting');
        scheduleRetry();
      }
    };
    post(channel, { type: 'request', clientId });
    scheduleRetry(1800);
  };

  channel.onmessage = event => {
    const message = event.data as MirrorSignal | undefined;
    if (!message || typeof message !== 'object') return;
    if (message.type === 'host-stop') {
      connected = false;
      closePeer();
      onStatus('waiting');
      scheduleRetry(700);
      return;
    }
    if (message.clientId !== clientId) return;
    if (message.type === 'offer') {
      if (!pc) return;
      void (async () => {
        try {
          await pc!.setRemoteDescription(message.sdp);
          for (const candidate of pendingCandidates.splice(0)) {
            await pc!.addIceCandidate(candidate).catch(() => {});
          }
          const answer = await pc!.createAnswer();
          await pc!.setLocalDescription(answer);
          post(channel, {
            type: 'answer',
            clientId,
            sdp: pc!.localDescription?.toJSON() || answer
          });
        } catch {
          onStatus('waiting');
          scheduleRetry();
        }
      })();
    } else if (message.type === 'host-ice') {
      if (pc?.remoteDescription) void pc.addIceCandidate(message.candidate).catch(() => {});
      else pendingCandidates.push(message.candidate);
    }
  };

  startPeer();
  return () => {
    stopped = true;
    clearRetry();
    post(channel, { type: 'bye', clientId });
    channel.close();
    closePeer();
    onStatus('waiting');
  };
}

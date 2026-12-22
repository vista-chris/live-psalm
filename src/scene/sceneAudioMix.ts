import { normaliseMediaVolume } from './types';

/**
 * Per-media broadcast audio routing.
 *
 * The scene canvases own their HTMLVideoElements. When a canvas is the
 * broadcast surface it hands those elements to this mixer: each one is routed
 * through a gain node into a single MediaStreamAudioDestinationNode, never to
 * the local speakers. The resulting track is what the stream encoder already
 * consumes through sceneAudio.ts (alongside microphone/interface inputs).
 */

export interface SceneAudioMediaSource {
  id: string;
  video: HTMLVideoElement | null;
  audioEnabled: boolean;
  volume: number;
}

interface MediaRoute {
  video: HTMLVideoElement;
  source: MediaElementAudioSourceNode;
  gain: GainNode;
  enabled: boolean;
}

interface InputRoute {
  source: MediaStreamAudioSourceNode;
  gain: GainNode;
}

const GAIN_SMOOTHING_SECONDS = 0.015;

function disconnectQuietly(node: { disconnect: () => void } | null | undefined) {
  try {
    node?.disconnect();
  } catch {
    /* already disconnected */
  }
}

export class SceneAudioMixer {
  private readonly destination: MediaStreamAudioDestinationNode;
  private readonly mediaNodes = new Map<string, MediaRoute>();
  /** A media element can only ever belong to one MediaElementAudioSourceNode. */
  private readonly mediaSources = new WeakMap<HTMLVideoElement, MediaElementAudioSourceNode>();
  private readonly inputNodes = new Map<string, InputRoute>();

  constructor(private readonly context: AudioContext) {
    this.destination = context.createMediaStreamDestination();
    try {
      this.destination.channelCount = 2;
    } catch {
      /* the destination keeps its default channel count */
    }
  }

  get track(): MediaStreamTrack | null {
    return this.destination.stream.getAudioTracks()[0] || null;
  }

  /** Whether the mix currently has any audible contributor worth publishing. */
  hasSources(): boolean {
    if (this.inputNodes.size > 0) return true;
    for (const route of this.mediaNodes.values()) {
      if (route.enabled) return true;
    }
    return false;
  }

  addInput(id: string, stream: MediaStream): void {
    this.removeInput(id);
    const source = this.context.createMediaStreamSource(stream);
    const gain = this.context.createGain();
    gain.gain.value = 1;
    source.connect(gain);
    gain.connect(this.destination);
    this.inputNodes.set(id, { source, gain });
  }

  removeInput(id: string): void {
    const route = this.inputNodes.get(id);
    if (!route) return;
    disconnectQuietly(route.source);
    disconnectQuietly(route.gain);
    this.inputNodes.delete(id);
  }

  /**
   * Reconciles media routes with the current scene document. Existing routes
   * are reused so a volume change never calls createMediaElementSource twice
   * for the same video (which the Web Audio API forbids).
   */
  syncMedia(elements: ReadonlyArray<SceneAudioMediaSource>): void {
    const currentIds = new Set(elements.map(element => element.id));
    for (const id of [...this.mediaNodes.keys()]) {
      if (!currentIds.has(id)) this.removeMediaNode(id);
    }

    for (const element of elements) {
      const video = element.video;
      if (!video) {
        this.removeMediaNode(element.id);
        continue;
      }

      let route = this.mediaNodes.get(element.id);
      if (route && route.video !== video) {
        this.removeMediaNode(element.id);
        route = undefined;
      }
      if (!route) {
        try {
          let source = this.mediaSources.get(video);
          if (!source) {
            source = this.context.createMediaElementSource(video);
            this.mediaSources.set(video, source);
          }
          const gain = this.context.createGain();
          gain.gain.value = 0;
          source.connect(gain);
          gain.connect(this.destination);
          route = { video, source, gain, enabled: false };
          this.mediaNodes.set(element.id, route);
        } catch {
          /* a missing/invalid media element must not break the rest of the mix */
          continue;
        }
      }

      route.enabled = element.audioEnabled === true;
      const level = route.enabled ? normaliseMediaVolume(element.volume) : 0;
      try {
        video.muted = !route.enabled;
      } catch {
        /* media element may be tearing down */
      }
      try {
        route.gain.gain.setTargetAtTime(level, this.context.currentTime, GAIN_SMOOTHING_SECONDS);
      } catch {
        try {
          route.gain.gain.value = level;
        } catch {
          /* detached gain node */
        }
      }

      if (route.enabled && video.paused) {
        try {
          const playback = video.play();
          void playback?.catch(() => {});
        } catch {
          /* autoplay policy will be retried on the next user gesture */
        }
      }
    }
  }

  dispose(): void {
    for (const id of [...this.mediaNodes.keys()]) this.removeMediaNode(id);
    for (const id of [...this.inputNodes.keys()]) this.removeInput(id);
    try {
      void this.context.close().catch(() => {});
    } catch {
      /* already closed */
    }
  }

  private removeMediaNode(id: string): void {
    const route = this.mediaNodes.get(id);
    if (!route) return;
    try {
      route.gain.gain.value = 0;
    } catch {
      /* detached gain node */
    }
    disconnectQuietly(route.source);
    disconnectQuietly(route.gain);
    try {
      route.video.muted = true;
    } catch {
      /* media element already detached */
    }
    this.mediaNodes.delete(id);
  }
}

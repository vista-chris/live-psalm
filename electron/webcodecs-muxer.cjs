'use strict';

/**
 * Minimal ISO/IEC 13818-1 MPEG-TS muxer for the WebCodecs encoder output.
 *
 * The WebCodecs path used to feed two timestamp-less elementary streams
 * (raw H.264 and raw ADTS AAC) into FFmpeg.  FFmpeg therefore had to invent
 * timestamps from packet arrival ("-use_wallclock_as_timestamps") or from
 * sample/frame counts, and the renderer's actual presentation timestamps were
 * lost.  This muxer carries the encoder's PTS through a real container:
 *
 *   - one PES packet per WebCodecs EncodedVideoChunk / EncodedAudioChunk;
 *   - 90 kHz PTS (ticks wrap at 33 bits, as required by MPEG-TS);
 *   - a PAT/PMT pair describing the video (H.264, 0x1B) and AAC (ADTS, 0x0F)
 *     streams, repeated periodically and ahead of every keyframe;
 *   - PCR on video packets (about every 100 ms and on every keyframe);
 *   - random-access indicator on video keyframes.
 *
 * Timestamps are supplied by the caller in microseconds on the shared
 * WebCodecs session clock.  The muxer never reads the wall clock.
 */

const TS_PACKET_SIZE = 188;
const TS_CLOCK_HZ = 90_000;
const PTS_MODULUS = 2 ** 33;

function asBuffer(data) {
  if (Buffer.isBuffer(data)) return data;
  if (ArrayBuffer.isView(data)) {
    return Buffer.from(data.buffer, data.byteOffset, data.byteLength);
  }
  if (data instanceof ArrayBuffer) return Buffer.from(data);
  throw new TypeError('MPEG-TS payload must be binary data.');
}

function toPts33(timestampUs) {
  const value = Math.max(0, Math.round(Number(timestampUs) * (TS_CLOCK_HZ / 1_000_000)));
  return ((value % PTS_MODULUS) + PTS_MODULUS) % PTS_MODULUS;
}

function writePts(packet, offset, pts33) {
  packet[offset] = 0x21 | ((Math.floor(pts33 / 2 ** 30) << 1) & 0x0e);
  packet[offset + 1] = Math.floor(pts33 / 2 ** 22) & 0xff;
  packet[offset + 2] = ((Math.floor(pts33 / 2 ** 15) & 0x7f) << 1) | 0x01;
  packet[offset + 3] = Math.floor(pts33 / 2 ** 7) & 0xff;
  packet[offset + 4] = ((pts33 & 0x7f) << 1) | 0x01;
}

function writePcr(packet, offset, pcr33) {
  packet[offset] = Math.floor(pcr33 / 2 ** 25) & 0xff;
  packet[offset + 1] = Math.floor(pcr33 / 2 ** 17) & 0xff;
  packet[offset + 2] = Math.floor(pcr33 / 2 ** 9) & 0xff;
  packet[offset + 3] = Math.floor(pcr33 / 2 ** 1) & 0xff;
  packet[offset + 4] = ((pcr33 & 1) << 7) | 0x7e;
  packet[offset + 5] = 0;
}

/** MPEG-2 CRC-32 (non-reflected, polynomial 0x04C11DB7, init 0xFFFFFFFF, no xorout). */
function crc32Mpeg(bytes) {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i += 1) {
    crc ^= bytes[i] << 24;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = crc & 0x80000000 ? ((crc << 1) ^ 0x04c11db7) >>> 0 : (crc << 1) >>> 0;
    }
  }
  return crc >>> 0;
}

function buildPatSection(programNumber, pmtPid) {
  const sectionLength = 13;
  const section = Buffer.alloc(16);
  section[0] = 0x00;
  section[1] = 0xb0 | ((sectionLength >> 8) & 0x0f);
  section[2] = sectionLength & 0xff;
  section.writeUInt16BE(0x0001, 3); // transport_stream_id
  section[5] = 0xc1; // reserved (11), version 0, current_next 1
  section[6] = 0; // section_number
  section[7] = 0; // last_section_number
  section.writeUInt16BE(programNumber, 8);
  section.writeUInt16BE(0xe000 | (pmtPid & 0x1fff), 10);
  section.writeUInt32BE(crc32Mpeg(section.subarray(0, 12)), 12);
  return section;
}

function buildPmtSection(programNumber, pcrPid, streams) {
  const sectionLength = 13 + streams.length * 5;
  const section = Buffer.alloc(3 + sectionLength);
  section[0] = 0x02;
  section[1] = 0xb0 | ((sectionLength >> 8) & 0x0f);
  section[2] = sectionLength & 0xff;
  section.writeUInt16BE(programNumber, 3);
  section[5] = 0xc1;
  section[6] = 0;
  section[7] = 0;
  section.writeUInt16BE(0xe000 | (pcrPid & 0x1fff), 8);
  section.writeUInt16BE(0xf000, 10); // program_info_length = 0
  let offset = 12;
  for (const stream of streams) {
    section[offset++] = stream.streamType;
    section.writeUInt16BE(0xe000 | (stream.pid & 0x1fff), offset);
    offset += 2;
    section.writeUInt16BE(0xf000, offset); // ES_info_length = 0
    offset += 2;
  }
  section.writeUInt32BE(crc32Mpeg(section.subarray(0, section.length - 4)), section.length - 4);
  return section;
}

class MpegTsMuxer {
  constructor({ hasAudio = true } = {}) {
    this.hasAudio = Boolean(hasAudio);
    this.pmtPid = 0x1000;
    this.videoPid = 0x0100;
    this.audioPid = 0x0101;
    this.programNumber = 1;
    this._continuity = new Map();
    this._lastPsiUs = null;
    this._lastPcrUs = null;
    this._lastVideoPtsTicks = null;
    this._lastAudioPtsTicks = null;
    this.psiIntervalUs = 250_000;
    this.pcrIntervalUs = 100_000;
    this.stats = {
      videoPackets: 0,
      audioPackets: 0,
      psiPackets: 0,
      videoDiscontinuities: 0,
      audioDiscontinuities: 0
    };
  }

  _nextContinuity(pid) {
    const current = this._continuity.get(pid) || 0;
    this._continuity.set(pid, (current + 1) & 0x0f);
    return current;
  }

  _makeSectionPacket(pid, section) {
    const packet = Buffer.alloc(TS_PACKET_SIZE, 0xff);
    packet[0] = 0x47;
    packet[1] = 0x40 | ((pid >> 8) & 0x1f);
    packet[2] = pid & 0xff;
    packet[3] = 0x10 | this._nextContinuity(pid);
    packet[4] = 0; // pointer_field
    section.copy(packet, 5);
    return packet;
  }

  _psiPackets() {
    const streams = [{ streamType: 0x1b, pid: this.videoPid }];
    if (this.hasAudio) streams.push({ streamType: 0x0f, pid: this.audioPid });
    return [
      this._makeSectionPacket(0x0000, buildPatSection(this.programNumber, this.pmtPid)),
      this._makeSectionPacket(this.pmtPid, buildPmtSection(this.programNumber, this.videoPid, streams))
    ];
  }

  _maybePsi(timestampUs, force = false) {
    if (
      this._lastPsiUs !== null &&
      !force &&
      timestampUs - this._lastPsiUs < this.psiIntervalUs
    ) {
      return [];
    }
    this._lastPsiUs = timestampUs;
    this.stats.psiPackets += 2;
    return this._psiPackets();
  }

  _packetizePes(pes, pid, { pcrUs = null, randomAccess = false } = {}) {
    const packets = [];
    let offset = 0;
    let first = true;
    while (offset < pes.length) {
      const remaining = pes.length - offset;
      let adaptationLength = null;
      let flags = 0;
      if (first && (pcrUs !== null || randomAccess)) {
        if (randomAccess) flags |= 0x40;
        if (pcrUs !== null) flags |= 0x10;
        adaptationLength = 1 + (pcrUs !== null ? 6 : 0);
        const capacity = 183 - adaptationLength;
        if (remaining <= capacity) adaptationLength = 183 - remaining;
      } else if (remaining < 184) {
        adaptationLength = 183 - remaining;
      }

      const capacity = adaptationLength === null ? 184 : 183 - adaptationLength;
      const take = Math.min(remaining, capacity);
      const packet = Buffer.alloc(TS_PACKET_SIZE, 0xff);
      packet[0] = 0x47;
      packet[1] = (first ? 0x40 : 0x00) | ((pid >> 8) & 0x1f);
      packet[2] = pid & 0xff;
      packet[3] = ((adaptationLength === null ? 0x10 : 0x30) | this._nextContinuity(pid)) & 0xff;
      let payloadOffset = 4;
      if (adaptationLength !== null) {
        packet[4] = adaptationLength;
        payloadOffset = 5 + adaptationLength;
        if (adaptationLength > 0) {
          packet[5] = flags;
          if (pcrUs !== null) writePcr(packet, 6, pcrUs);
        }
      }
      pes.copy(packet, payloadOffset, offset, offset + take);
      packets.push(packet);
      offset += take;
      first = false;
    }
    return packets;
  }

  _makePes(data, { streamId, pid, timestampUs, durationUs, key }) {
    const isVideo = pid === this.videoPid;
    const pts33 = isVideo ? this._videoTimestamp(timestampUs) : this._audioTimestamp(timestampUs);
    const header = Buffer.alloc(14);
    header[0] = 0x00;
    header[1] = 0x00;
    header[2] = 0x01;
    header[3] = streamId;
    const payloadLength = data.length;
    const pesLength = 3 + 5 + payloadLength;
    const declaredLength = isVideo ? (pesLength <= 0xffff ? pesLength : 0) : pesLength;
    if (!isVideo && declaredLength > 0xffff) {
      throw new RangeError('AAC access unit is too large for an MPEG-TS PES packet.');
    }
    header.writeUInt16BE(declaredLength, 4);
    header[6] = 0x80; // '10' marker bits
    header[7] = 0x80; // PTS only (no DTS; WebCodecs H.264 realtime output is DTS == PTS)
    header[8] = 5; // PES_header_data_length
    writePts(header, 9, pts33);
    return {
      pts33,
      pes: Buffer.concat([header, data])
    };
  }

  _videoTimestamp(timestampUs) {
    let ticks = toPts33(timestampUs);
    if (this._lastVideoPtsTicks !== null) {
      if (ticks <= this._lastVideoPtsTicks) {
        if (this._lastVideoPtsTicks - ticks > 90) this.stats.videoDiscontinuities += 1;
        ticks = this._lastVideoPtsTicks + 1;
      }
    }
    this._lastVideoPtsTicks = ticks;
    return ticks;
  }

  _audioTimestamp(timestampUs) {
    let ticks = toPts33(timestampUs);
    if (this._lastAudioPtsTicks !== null) {
      if (ticks <= this._lastAudioPtsTicks) {
        if (this._lastAudioPtsTicks - ticks > 90) this.stats.audioDiscontinuities += 1;
        ticks = this._lastAudioPtsTicks + 1;
      }
    }
    this._lastAudioPtsTicks = ticks;
    return ticks;
  }

  pushVideo(data, { timestampUs, durationUs = 0, key = false } = {}) {
    if (!Number.isFinite(timestampUs)) throw new TypeError('Video timestampUs must be finite.');
    const payload = asBuffer(data);
    if (payload.length === 0) return Buffer.alloc(0);
    const timestamp = Number(timestampUs);
    const { pes, pts33 } = this._makePes(payload, {
      streamId: 0xe0,
      pid: this.videoPid,
      timestampUs: timestamp,
      durationUs,
      key
    });
    const out = [];
    const psi = this._maybePsi(timestamp, Boolean(key));
    if (psi.length) out.push(...psi);
    const pcrDue =
      key || this._lastPcrUs === null || timestamp - this._lastPcrUs >= this.pcrIntervalUs;
    let pcr33 = null;
    if (pcrDue) {
      // PTS is on a 90 kHz clock; PCR base uses the same 90 kHz ticks.
      pcr33 = pts33;
      this._lastPcrUs = timestamp;
    }
    out.push(
      ...this._packetizePes(pes, this.videoPid, {
        pcrUs: pcr33,
        randomAccess: Boolean(key)
      })
    );
    this.stats.videoPackets += 1;
    return Buffer.concat(out);
  }

  pushAudio(data, { timestampUs, durationUs = 0 } = {}) {
    if (!this.hasAudio) {
      throw new Error('Cannot push audio into a video-only MPEG-TS muxer.');
    }
    if (!Number.isFinite(timestampUs)) throw new TypeError('Audio timestampUs must be finite.');
    const payload = asBuffer(data);
    if (payload.length === 0) return Buffer.alloc(0);
    const timestamp = Number(timestampUs);
    const { pes, pts33 } = this._makePes(payload, {
      streamId: 0xc0,
      pid: this.audioPid,
      timestampUs: timestamp,
      durationUs,
      key: false
    });
    const out = [];
    const psi = this._maybePsi(timestamp, false);
    if (psi.length) out.push(...psi);
    out.push(...this._packetizePes(pes, this.audioPid));
    this.stats.audioPackets += 1;
    return Buffer.concat(out);
  }
}

module.exports = {
  MpegTsMuxer,
  crc32Mpeg,
  toPts33,
  writePts
};

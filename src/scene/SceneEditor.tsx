import React from 'react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter } from '../components/ui/dialog';
import { Input } from '../components/ui/input';
import { Field } from '../components/ui/field';
import { Label } from '../components/ui/label';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '../components/ui/select';
import { Slider } from '../components/ui/slider';
import { Switch } from '../components/ui/switch';
import { SceneCanvas } from './SceneCanvas';
import { sceneLibrary, useSceneLibrary } from './store';
import { listAudioDevices, listDesktopSources, listVideoDevices } from './sources';
import { getElectronIpc } from '../services/electronBridge';
import { SYSTEM_FONTS, useFontLibrary } from '../services/fontLibrary';
import { alignFrame, snapLines, snapMove, snapToLines } from './editing';
import {
  AudioInputElement,
  BrowserElement,
  CameraElement,
  CaptureElement,
  createAudioInputElement,
  createBrowserElement,
  createCameraElement,
  createCaptureElement,
  createId,
  createImageElement,
  createMediaElement,
  createNdiElement,
  createPresentationElement,
  createSceneSourceElement,
  createShapeElement,
  createTextElement,
  createVideoDeviceElement,
  MediaElement,
  PresentationElement,
  SceneSourceElement,
  VideoDeviceElement,
  ImageElement,
  SceneDocument,
  SceneElement,
  SceneFrame,
  ShapeElement,
  TextElement,
  SceneGroup,
  ElementAnimation,
  SceneCrop
} from './types';
import { MediaAsset, Slide, Theme } from '../types/presentation';

type Handle = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w' | 'rotate';

const HANDLES: { id: Handle; x: number; y: number; cursor: string }[] = [
  { id: 'nw', x: 0, y: 0, cursor: 'nwse-resize' },
  { id: 'n', x: 0.5, y: 0, cursor: 'ns-resize' },
  { id: 'ne', x: 1, y: 0, cursor: 'nesw-resize' },
  { id: 'e', x: 1, y: 0.5, cursor: 'ew-resize' },
  { id: 'se', x: 1, y: 1, cursor: 'nwse-resize' },
  { id: 's', x: 0.5, y: 1, cursor: 'ns-resize' },
  { id: 'sw', x: 0, y: 1, cursor: 'nesw-resize' },
  { id: 'w', x: 0, y: 0.5, cursor: 'ew-resize' }
];

const MIN_SIZE = 24;
/** Magnetism reach in *screen* pixels; converted to scene units per zoom. */
const SNAP_SCREEN_PX = 8;
const CROPPABLE_TYPES = new Set<SceneElement['type']>([
  'image',
  'media',
  'camera',
  'display',
  'window',
  'videoDevice',
  'browser'
]);
const canCropElement = (element: SceneElement) => CROPPABLE_TYPES.has(element.type);

interface SceneEditorProps {
  scene: SceneDocument | null;
  onClose: () => void;
  slide: Slide | null;
  theme: Theme;
  mediaList?: MediaAsset[];
  countdownText?: string;
}

export const SceneEditor: React.FC<SceneEditorProps> = ({
  scene,
  onClose,
  slide,
  theme,
  mediaList = [],
  countdownText
}) => {
  const [draft, setDraft] = React.useState<SceneDocument | null>(scene);
  const [selectedId, setSelectedId] = React.useState<string | null>(null);
  const [selectedIds, setSelectedIds] = React.useState<string[]>([]);
  const [editingTextId, setEditingTextId] = React.useState<string | null>(null);
  const [zoom, setZoom] = React.useState(0.5);
  const [snapEnabled, setSnapEnabled] = React.useState(true);
  const [guides, setGuides] = React.useState<{ x?: number; y?: number }>({});
  const [marquee, setMarquee] = React.useState<{ x: number; y: number; width: number; height: number } | null>(null);
  const [cropPreview, setCropPreview] = React.useState<{
    elementId: string;
    startFrame: SceneFrame;
  } | null>(null);
  const [contextMenu, setContextMenu] = React.useState<{
    x: number;
    y: number;
    elementId: string | null;
  } | null>(null);
  const [contextSubmenu, setContextSubmenu] = React.useState<'transform' | null>(null);
  const [sourceDialogId, setSourceDialogId] = React.useState<string | null>(null);
  const [history, setHistory] = React.useState<SceneDocument[]>(scene ? [scene] : []);
  const [historyIndex, setHistoryIndex] = React.useState(0);
  const [layerDragId, setLayerDragId] = React.useState<string | null>(null);
  const [clipboard, setClipboard] = React.useState<SceneElement | null>(null);
  const [ndiOpen, setNdiOpen] = React.useState(false);
  const [ndiSources, setNdiSources] = React.useState<{ name: string; url?: string }[]>([]);
  const [selectedNdiSource, setSelectedNdiSource] = React.useState('');
  const [ndiLoading, setNdiLoading] = React.useState(false);
  const [ndiError, setNdiError] = React.useState('');
  const stageRef = React.useRef<HTMLDivElement>(null);
  const lastMoveAtRef = React.useRef(0);
  const stageContainerRef = React.useRef<HTMLDivElement>(null);
  const dialogContentRef = React.useRef<HTMLDivElement>(null);
  const dragRef = React.useRef<{
    handle: Handle;
    startX: number;
    startY: number;
    frame: SceneFrame;
    centerX: number;
    centerY: number;
    startAngle: number;
    initialFrames?: Record<string, SceneFrame>;
    crop?: SceneCrop;
  } | null>(null);
  const marqueeRef = React.useRef<{
    startX: number;
    startY: number;
    additive: boolean;
    initial: string[];
  } | null>(null);

  React.useEffect(() => {
    setDraft(scene);
    setHistory(scene ? [scene] : []);
    setHistoryIndex(0);
    const lastId = scene?.elements[scene.elements.length - 1]?.id || null;
    setSelectedId(lastId);
    setSelectedIds(lastId ? [lastId] : []);
    setEditingTextId(null);
  }, [scene]);

  const selected = draft?.elements.find(element => element.id === selectedId) || null;
  const selectedElements = draft?.elements.filter(element => selectedIds.includes(element.id)) || [];
  const selectedGroup = selected?.groupId
    ? (draft?.groups || []).find(group => group.id === selected.groupId) || null
    : null;
  const editingTextElement =
    draft?.elements.find(element => element.id === editingTextId) || null;

  const apply = React.useCallback(
    (next: SceneDocument, recordHistory = true) => {
      setDraft(next);
      if (!recordHistory) return;
      setHistory(previous => {
        const trimmed = previous.slice(0, historyIndex + 1);
        const withNext = [...trimmed, next].slice(-60);
        setHistoryIndex(withNext.length - 1);
        return withNext;
      });
    },
    [historyIndex]
  );

  const patchElement = React.useCallback(
    (elementId: string, patch: Partial<SceneElement>, recordHistory = true) => {
      if (!draft) return;
      const next: SceneDocument = {
        ...draft,
        elements: draft.elements.map(element =>
          element.id === elementId ? ({ ...element, ...patch } as SceneElement) : element
        )
      };
      apply(next, recordHistory);
    },
    [apply, draft]
  );

  const patchFrame = React.useCallback(
    (elementId: string, frame: Partial<SceneFrame>, recordHistory = false) => {
      if (!draft) return;
      const next: SceneDocument = {
        ...draft,
        elements: draft.elements.map(element =>
          element.id === elementId ? { ...element, frame: { ...element.frame, ...frame } } : element
        )
      };
      apply(next, recordHistory);
    },
    [apply, draft]
  );

  const patchFrames = React.useCallback(
    (updates: Record<string, Partial<SceneFrame>>, recordHistory = false) => {
      if (!draft) return;
      const next: SceneDocument = {
        ...draft,
        elements: draft.elements.map(element =>
          updates[element.id]
            ? { ...element, frame: { ...element.frame, ...updates[element.id] } }
            : element
        )
      };
      apply(next, recordHistory);
    },
    [apply, draft]
  );

  const selectSingle = (elementId: string | null) => {
    setSelectedId(elementId);
    setSelectedIds(elementId ? [elementId] : []);
  };

  const toggleSelection = (elementId: string) => {
    const next = selectedIds.includes(elementId)
      ? selectedIds.filter(id => id !== elementId)
      : [...selectedIds, elementId];
    setSelectedIds(next);
    setSelectedId(next.includes(elementId) ? elementId : next[next.length - 1] || null);
  };

  const groupSelection = () => {
    if (!draft || selectedElements.length < 2) return;
    const groupId = createId('group');
    const group: SceneGroup = {
      id: groupId,
      name: `Group ${(draft.groups || []).length + 1}`
    };
    apply({
      ...draft,
      groups: [...(draft.groups || []), group],
      elements: draft.elements.map(element =>
        selectedIds.includes(element.id) ? { ...element, groupId } : element
      )
    });
  };

  const ungroupSelection = () => {
    if (!draft) return;
    const groupIds = new Set(
      draft.elements
        .filter(element => selectedIds.includes(element.id) || element.id === selectedId)
        .map(element => element.groupId)
        .filter((id): id is string => Boolean(id))
    );
    if (groupIds.size === 0) return;
    apply({
      ...draft,
      groups: (draft.groups || []).filter(group => !groupIds.has(group.id)),
      elements: draft.elements.map(element =>
        element.groupId && groupIds.has(element.groupId)
          ? { ...element, groupId: undefined }
          : element
      )
    });
  };

  const patchGroup = (groupId: string, patch: Partial<SceneGroup>) => {
    if (!draft) return;
    apply({
      ...draft,
      groups: (draft.groups || []).map(group =>
        group.id === groupId ? { ...group, ...patch } : group
      )
    });
  };

  const fitToView = React.useCallback(() => {
    const container = stageContainerRef.current;
    if (!container || !draft) return;
    const availableWidth = container.clientWidth - 32;
    const availableHeight = container.clientHeight - 32;
    const byWidth = availableWidth / draft.canvas.width;
    const byHeight = availableHeight > 0 ? availableHeight / draft.canvas.height : byWidth;
    setZoom(Math.max(0.1, Math.min(1, byWidth, byHeight)));
  }, [draft]);

  // Start fitted to the available stage area instead of the old fixed 50%.
  const fitToViewRef = React.useRef(fitToView);
  fitToViewRef.current = fitToView;
  React.useEffect(() => {
    if (!scene) return;
    const frame = requestAnimationFrame(() => fitToViewRef.current());
    return () => cancelAnimationFrame(frame);
  }, [scene?.id]);

  const undo = () => {
    if (historyIndex <= 0) return;
    const nextIndex = historyIndex - 1;
    setHistoryIndex(nextIndex);
    setDraft(history[nextIndex]);
  };

  const redo = () => {
    if (historyIndex >= history.length - 1) return;
    const nextIndex = historyIndex + 1;
    setHistoryIndex(nextIndex);
    setDraft(history[nextIndex]);
  };

  const scenePoint = (event: { clientX: number; clientY: number }) => {
    const rect = stageRef.current?.getBoundingClientRect();
    if (!rect || !draft) return { x: 0, y: 0 };
    return { x: (event.clientX - rect.left) / zoom, y: (event.clientY - rect.top) / zoom };
  };

  const hitTest = (x: number, y: number): SceneElement | null => {
    if (!draft) return null;
    const ordered = [...draft.elements].sort((a, b) => b.zIndex - a.zIndex);
    return (
      ordered.find(element => {
        if (!element.visible) return false;
        const { frame } = element;
        return x >= frame.x && x <= frame.x + frame.width && y >= frame.y && y <= frame.y + frame.height;
      }) || null
    );
  };

  const onStagePointerDown = (event: React.PointerEvent) => {
    if (!draft || event.button !== 0) return;
    const { x, y } = scenePoint(event);
    const hit = hitTest(x, y);
    const additive = event.shiftKey || event.ctrlKey || event.metaKey;
    setContextMenu(null);
    if (!hit) {
      if (!additive) selectSingle(null);
      event.currentTarget.setPointerCapture(event.pointerId);
      marqueeRef.current = {
        startX: x,
        startY: y,
        additive,
        initial: additive ? [...selectedIds] : []
      };
      setMarquee({ x, y, width: 0, height: 0 });
      return;
    }
    setMarquee(null);
    marqueeRef.current = null;
    let effectiveSelection = selectedIds;
    if (additive) {
      if (selectedIds.includes(hit.id)) {
        toggleSelection(hit.id);
        return;
      }
      effectiveSelection = [...selectedIds, hit.id];
      setSelectedIds(effectiveSelection);
      setSelectedId(hit.id);
    } else if (!selectedIds.includes(hit.id)) {
      selectSingle(hit.id);
      effectiveSelection = [hit.id];
    }
    if (hit.locked) return;
    const affectedIds = hit.groupId
      ? draft.elements.filter(element => element.groupId === hit.groupId && !element.locked).map(element => element.id)
      : effectiveSelection.length > 1
      ? effectiveSelection.filter(id => !draft.elements.find(element => element.id === id)?.locked)
      : [hit.id];
    const initialFrames: Record<string, SceneFrame> = {};
    for (const id of affectedIds) {
      const element = draft.elements.find(item => item.id === id);
      if (element) initialFrames[id] = { ...element.frame };
    }
    event.currentTarget.setPointerCapture(event.pointerId);
    dragRef.current = {
      handle: 'nw',
      startX: x,
      startY: y,
      frame: { ...hit.frame },
      centerX: hit.frame.x + hit.frame.width / 2,
      centerY: hit.frame.y + hit.frame.height / 2,
      startAngle: 0,
      initialFrames
    };
    moveState.current = { mode: 'move', elementId: hit.id, elementIds: affectedIds };
  };

  const onStageDoubleClick = (event: React.MouseEvent) => {
    if (!draft) return;
    const { x, y } = scenePoint(event);
    const hit = hitTest(x, y);
    if (hit?.type === 'text' && !hit.locked && !hit.binding) {
      selectSingle(hit.id);
      setEditingTextId(hit.id);
    }
  };

  const onStageContextMenu = (event: React.MouseEvent) => {
    if (!draft) return;
    event.preventDefault();
    event.stopPropagation();
    const { x, y } = scenePoint(event);
    const hit = hitTest(x, y);
    if (hit) {
      if (!selectedIds.includes(hit.id)) {
        selectSingle(hit.id);
      } else {
        setSelectedId(hit.id);
      }
    }
    const menuWidth = 224;
    const menuHeight = 356;
    const bounds = dialogContentRef.current?.getBoundingClientRect();
    const anchorX = bounds ? event.clientX - bounds.left : event.clientX;
    const anchorY = bounds ? event.clientY - bounds.top : event.clientY;
    const maxX = bounds ? bounds.width - menuWidth - 8 : window.innerWidth - menuWidth - 8;
    const maxY = bounds ? bounds.height - menuHeight - 8 : window.innerHeight - menuHeight - 8;
    setContextMenu({
      x: Math.max(8, Math.min(anchorX, maxX)),
      y: Math.max(8, Math.min(anchorY, maxY)),
      elementId: hit?.id || null
    });
    setContextSubmenu(null);
  };

  const moveState = React.useRef<{
    mode: 'move' | 'resize' | 'rotate' | 'crop';
    elementId: string;
    elementIds?: string[];
  } | null>(null);

  const onHandlePointerDown = (event: React.PointerEvent, handle: Handle) => {
    if (!selected || selected.locked) return;
    if (event.button !== 0) return;
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    const { x, y } = scenePoint(event);
    dragRef.current = {
      handle,
      startX: x,
      startY: y,
      frame: { ...selected.frame },
      crop: selected.crop
        ? { ...selected.crop }
        : { left: 0, top: 0, right: 0, bottom: 0 },
      centerX: selected.frame.x + selected.frame.width / 2,
      centerY: selected.frame.y + selected.frame.height / 2,
      startAngle: Math.atan2(y - (selected.frame.y + selected.frame.height / 2), x - (selected.frame.x + selected.frame.width / 2))
    };
    const cropMode = event.altKey && handle !== 'rotate' && canCropElement(selected);
    setCropPreview(cropMode ? { elementId: selected.id, startFrame: { ...selected.frame } } : null);
    moveState.current = {
      mode: cropMode ? 'crop' : handle === 'rotate' ? 'rotate' : 'resize',
      elementId: selected.id
    };
  };

  React.useEffect(() => {
    // The snap threshold is in scene units, so it must follow the zoom: a fixed
    // 6 scene px is barely 2 screen px when zoomed out, which made snapping
    // appear to do nothing.
    const snapThreshold = SNAP_SCREEN_PX / Math.max(zoom, 0.05);
    const onMove = (event: PointerEvent) => {
      if (!draft) return;
      const now = performance.now();
      if (now - lastMoveAtRef.current < 16) return;
      lastMoveAtRef.current = now;
      const marqueeStart = marqueeRef.current;
      if (marqueeStart) {
        const { x, y } = scenePoint(event);
        const x1 = Math.min(marqueeStart.startX, x);
        const y1 = Math.min(marqueeStart.startY, y);
        const width = Math.abs(x - marqueeStart.startX);
        const height = Math.abs(y - marqueeStart.startY);
        setMarquee({ x: x1, y: y1, width, height });
        if (width > 0.5 || height > 0.5) {
          const hits = draft.elements
            .filter(element => {
              if (!element.visible || element.locked) return false;
              const frame = element.frame;
              return (
                frame.x < x1 + width &&
                frame.x + frame.width > x1 &&
                frame.y < y1 + height &&
                frame.y + frame.height > y1
              );
            })
            .map(element => element.id);
          const next = marqueeStart.additive
            ? Array.from(new Set([...marqueeStart.initial, ...hits]))
            : hits;
          setSelectedIds(next);
          setSelectedId(next[next.length - 1] || null);
        }
        return;
      }
      const drag = dragRef.current;
      const state = moveState.current;
      if (!drag || !state || !draft) return;
      const { x, y } = scenePoint(event);
      const dx = x - drag.startX;
      const dy = y - drag.startY;

      if (state.mode === 'move') {
        let nextX = drag.frame.x + dx;
        let nextY = drag.frame.y + dy;
        let guide: { x?: number; y?: number } = {};
        const movingIds = new Set(state.elementIds?.length ? state.elementIds : [state.elementId]);
        if (snapEnabled) {
          const others = draft.elements.filter(
            (element) => !movingIds.has(element.id) && element.visible
          );
          const snapped = snapMove(
            { ...drag.frame, x: nextX, y: nextY },
            others.map((element) => element.frame),
            draft.canvas,
            snapThreshold
          );
          nextX = snapped.x;
          nextY = snapped.y;
          guide = snapped.guides;
        }
        setGuides((previous) => (previous.x === guide.x && previous.y === guide.y ? previous : guide));
        if (state.elementIds && state.elementIds.length > 1 && drag.initialFrames) {
          const deltaX = Math.round(nextX) - drag.frame.x;
          const deltaY = Math.round(nextY) - drag.frame.y;
          const updates: Record<string, Partial<SceneFrame>> = {};
          for (const id of state.elementIds) {
            const start = drag.initialFrames[id];
            if (start) {
              updates[id] = { x: Math.round(start.x + deltaX), y: Math.round(start.y + deltaY) };
            }
          }
          patchFrames(updates);
        } else {
          patchFrame(state.elementId, { x: Math.round(nextX), y: Math.round(nextY) });
        }
        return;
      }

      if (state.mode === 'rotate') {
        const angle = Math.atan2(y - drag.centerY, x - drag.centerX);
        const degrees = Math.round(((angle * 180) / Math.PI + 90) % 360);
        patchFrame(state.elementId, { rotation: degrees });
        return;
      }

      if (state.mode === 'crop') {
        const startCrop = drag.crop || { left: 0, top: 0, right: 0, bottom: 0 };
        let { left, top, right, bottom } = startCrop;
        let x = drag.frame.x;
        let y = drag.frame.y;
        let width = drag.frame.width;
        let height = drag.frame.height;

        if (drag.handle.includes('w') || drag.handle.includes('e')) {
          const edge = drag.handle.includes('w') ? 'left' : 'right';
          const startWidth = drag.frame.width;
          const remaining = Math.max(0.001, 1 - startCrop.left - startCrop.right);
          const oldCrop = edge === 'left' ? startCrop.left : startCrop.right;
          const rawChange = edge === 'left' ? dx : -dx;
          const minChange = -(oldCrop / remaining) * startWidth;
          const maxChange = Math.min(
            startWidth - MIN_SIZE,
            ((0.9 - startCrop.left - startCrop.right) / remaining) * startWidth
          );
          const change = Math.min(maxChange, Math.max(minChange, rawChange));
          const nextCrop = Math.min(1, Math.max(0, oldCrop + (change / startWidth) * remaining));
          width = startWidth - change;
          if (edge === 'left') {
            x = drag.frame.x + change;
            left = nextCrop;
          } else {
            right = nextCrop;
          }
        }

        if (drag.handle.includes('n') || drag.handle.includes('s')) {
          const edge = drag.handle.includes('n') ? 'top' : 'bottom';
          const startHeight = drag.frame.height;
          const remaining = Math.max(0.001, 1 - startCrop.top - startCrop.bottom);
          const oldCrop = edge === 'top' ? startCrop.top : startCrop.bottom;
          const rawChange = edge === 'top' ? dy : -dy;
          const minChange = -(oldCrop / remaining) * startHeight;
          const maxChange = Math.min(
            startHeight - MIN_SIZE,
            ((0.9 - startCrop.top - startCrop.bottom) / remaining) * startHeight
          );
          const change = Math.min(maxChange, Math.max(minChange, rawChange));
          const nextCrop = Math.min(1, Math.max(0, oldCrop + (change / startHeight) * remaining));
          height = startHeight - change;
          if (edge === 'top') {
            y = drag.frame.y + change;
            top = nextCrop;
          } else {
            bottom = nextCrop;
          }
        }

        patchElement(
          state.elementId,
          {
            frame: {
              ...drag.frame,
              x: Math.round(x),
              y: Math.round(y),
              width: Math.max(MIN_SIZE, Math.round(width)),
              height: Math.max(MIN_SIZE, Math.round(height))
            },
            crop: {
              left: Number(left.toFixed(6)),
              top: Number(top.toFixed(6)),
              right: Number(right.toFixed(6)),
              bottom: Number(bottom.toFixed(6))
            }
          },
          false
        );
        return;
      }

      const frame = { ...drag.frame };
      let { x: left, y: top, width, height } = frame;
      const right = left + width;
      const bottom = top + height;
      let guide: { x?: number; y?: number } = {};
      const lines = snapEnabled
        ? snapLines(
            draft.elements
              .filter((element) => element.id !== state.elementId && element.visible)
              .map((element) => element.frame),
            draft.canvas
          )
        : null;

      if (drag.handle.includes('w')) {
        const target = lines ? snapToLines(left + dx, lines.x, snapThreshold) : { value: left + dx };
        if (lines && target.guide !== undefined) guide.x = target.guide;
        width = right - target.value;
        left = target.value;
      }
      if (drag.handle.includes('e')) {
        const target = lines ? snapToLines(right + dx, lines.x, snapThreshold) : { value: right + dx };
        if (lines && target.guide !== undefined) guide.x = target.guide;
        width = target.value - left;
      }
      if (drag.handle.includes('n')) {
        const target = lines ? snapToLines(top + dy, lines.y, snapThreshold) : { value: top + dy };
        if (lines && target.guide !== undefined) guide.y = target.guide;
        height = bottom - target.value;
        top = target.value;
      }
      if (drag.handle.includes('s')) {
        const target = lines ? snapToLines(bottom + dy, lines.y, snapThreshold) : { value: bottom + dy };
        if (lines && target.guide !== undefined) guide.y = target.guide;
        height = target.value - top;
      }

      setGuides((previous) => (previous.x === guide.x && previous.y === guide.y ? previous : guide));

      if (width < MIN_SIZE) width = MIN_SIZE;
      if (height < MIN_SIZE) height = MIN_SIZE;
      patchFrame(state.elementId, { x: Math.round(left), y: Math.round(top), width: Math.round(width), height: Math.round(height) });
    };

    const onUp = () => {
      if (marqueeRef.current) {
        marqueeRef.current = null;
        setMarquee(null);
        return;
      }
      if (!dragRef.current) return;
      dragRef.current = null;
      moveState.current = null;
      setCropPreview(null);
      setGuides({});
      if (draft) apply(draft, true);
    };

    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    return () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };
  }, [apply, draft, patchElement, patchFrame, patchFrames, snapEnabled, zoom]);

  React.useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      if (target && ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)) return;
      if (event.key === 'Escape' && contextMenu) {
        setContextMenu(null);
        return;
      }
      if (event.key === 'Escape') {
        selectSingle(null);
        return;
      }
      const modifier = event.ctrlKey || event.metaKey;
      if (modifier && event.key.toLowerCase() === 'z') {
        event.preventDefault();
        if (event.shiftKey) redo();
        else undo();
        return;
      }
      if (modifier && event.key.toLowerCase() === 'y') {
        event.preventDefault();
        redo();
        return;
      }
      if (modifier && event.key.toLowerCase() === 'c' && selected) {
        event.preventDefault();
        copySelected();
        return;
      }
      if (modifier && event.key.toLowerCase() === 'x' && selected) {
        event.preventDefault();
        cutSelected();
        return;
      }
      if (modifier && event.key.toLowerCase() === 'v' && clipboard) {
        event.preventDefault();
        pasteClipboard();
        return;
      }
      if ((event.key === 'Delete' || event.key === 'Backspace') && selected) {
        event.preventDefault();
        const ids = selectedIds.length > 0 ? selectedIds : [selected.id];
        apply({ ...draft!, elements: draft!.elements.filter(element => !ids.includes(element.id)) });
        selectSingle(null);
        return;
      }
      if (modifier && event.key.toLowerCase() === 'd' && selected) {
        event.preventDefault();
        duplicateElement(selected);
        return;
      }
      if (selected && !selected.locked && event.key.startsWith('Arrow')) {
        event.preventDefault();
        const step = event.shiftKey ? 10 : 1;
        const frame = { ...selected.frame };
        if (event.key === 'ArrowLeft') frame.x -= step;
        if (event.key === 'ArrowRight') frame.x += step;
        if (event.key === 'ArrowUp') frame.y -= step;
        if (event.key === 'ArrowDown') frame.y += step;
        patchFrame(selected.id, frame, true);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  const cloneElement = (element: SceneElement): SceneElement =>
    JSON.parse(JSON.stringify(element)) as SceneElement;

  const copySelected = () => {
    if (selected) setClipboard(cloneElement(selected));
  };

  const cutSelected = () => {
    if (!selected || !draft) return;
    setClipboard(cloneElement(selected));
    apply({ ...draft, elements: draft.elements.filter((element) => element.id !== selected.id) });
    selectSingle(null);
  };

  const pasteClipboard = () => {
    if (!draft || !clipboard) return;
    const maxZ = draft.elements.reduce((max, element) => Math.max(max, element.zIndex), 0);
    const copy = {
      ...cloneElement(clipboard),
      id: `${clipboard.id}-paste-${Math.random().toString(36).slice(2, 6)}`,
      name: `${clipboard.name} copy`,
      frame: { ...clipboard.frame, x: clipboard.frame.x + 24, y: clipboard.frame.y + 24 },
      zIndex: maxZ + 1,
      groupId: undefined
    };
    apply({ ...draft, elements: [...draft.elements, copy] });
    selectSingle(copy.id);
  };

  const setCanvasSize = (width: number, height: number) => {
    if (!draft) return;
    const w = Math.min(7680, Math.max(320, Math.round(width)));
    const h = Math.min(4320, Math.max(240, Math.round(height)));
    apply({ ...draft, canvas: { ...draft.canvas, width: w, height: h } });
  };

  const addElement = (element: SceneElement) => {
    if (!draft) return;
    const maxZ = draft.elements.reduce((max, item) => Math.max(max, item.zIndex), 0);
    apply({ ...draft, elements: [...draft.elements, { ...element, zIndex: maxZ + 1 }] });
    selectSingle(element.id);
  };

  const discoverNdiSources = async () => {
    setNdiLoading(true);
    setNdiError('');
    try {
      const ipc = getElectronIpc();
      if (!ipc) {
        setNdiError('NDI discovery requires the Live Psalms desktop app.');
        return;
      }
      const result = await ipc.invoke('ndi-list-sources', { force: true });
      if (result?.ok && Array.isArray(result.sources)) {
        setNdiSources(result.sources);
        if (result.sources.length === 0) {
          setNdiError('No NDI sources found. Make sure the source is online on the same network.');
        }
        if (result.sources[0]?.name) {
          setSelectedNdiSource(previous => previous || result.sources[0].name);
        }
      } else {
        setNdiError(result?.error || 'NDI discovery failed.');
      }
    } catch (error) {
      setNdiError(error instanceof Error ? error.message : 'NDI discovery failed.');
    } finally {
      setNdiLoading(false);
    }
  };

  const openNdiPicker = () => {
    setNdiOpen(true);
    if (ndiSources.length === 0 && !ndiLoading) void discoverNdiSources();
  };

  const addNdiSource = (sourceName: string) => {
    if (!sourceName) return;
    addElement(createNdiElement(sourceName));
    setNdiOpen(false);
  };

  const duplicateElement = (element: SceneElement) => {
    if (!draft) return;
    const copy = {
      ...element,
      id: `${element.id}-copy-${Math.random().toString(36).slice(2, 6)}`,
      frame: { ...element.frame, x: element.frame.x + 24, y: element.frame.y + 24 },
      zIndex: element.zIndex + 1,
      groupId: undefined
    } as SceneElement;
    apply({ ...draft, elements: [...draft.elements, copy] });
    selectSingle(copy.id);
  };

  const removeElement = (elementId: string) => {
    if (!draft) return;
    apply({ ...draft, elements: draft.elements.filter(element => element.id !== elementId) });
    if (selectedIds.includes(elementId) || selectedId === elementId) {
      const next = selectedIds.filter(id => id !== elementId);
      setSelectedIds(next);
      setSelectedId(next[next.length - 1] || null);
    }
  };

  const reorderLayers = (sourceId: string, targetId: string) => {
    if (!draft || sourceId === targetId) return;
    const topFirst = [...draft.elements].sort((a, b) => b.zIndex - a.zIndex);
    const from = topFirst.findIndex(element => element.id === sourceId);
    const to = topFirst.findIndex(element => element.id === targetId);
    if (from < 0 || to < 0) return;
    const [moved] = topFirst.splice(from, 1);
    topFirst.splice(to, 0, moved);
    apply({
      ...draft,
      elements: topFirst.map((element, index) => ({ ...element, zIndex: topFirst.length - 1 - index }))
    });
  };

  const reorderElement = (elementId: string, direction: 'up' | 'down') => {
    if (!draft) return;
    const ordered = [...draft.elements].sort((a, b) => a.zIndex - b.zIndex);
    const index = ordered.findIndex(element => element.id === elementId);
    const target = direction === 'up' ? index + 1 : index - 1;
    if (index < 0 || target < 0 || target >= ordered.length) return;
    [ordered[index], ordered[target]] = [ordered[target], ordered[index]];
    apply({ ...draft, elements: ordered.map((element, position) => ({ ...element, zIndex: position })) });
  };

  const save = () => {
    if (!draft) return;
    sceneLibrary.updateScene(draft.id, () => draft);
    onClose();
  };

  if (!scene || !draft) return null;

  const ordered = [...draft.elements].sort((a, b) => b.zIndex - a.zIndex);
  const contextElement = contextMenu?.elementId
    ? draft.elements.find(element => element.id === contextMenu.elementId) || null
    : null;
  const sourceDialogElement = sourceDialogId
    ? draft.elements.find(element => element.id === sourceDialogId) || null
    : null;
  const canFlipContext = Boolean(contextElement && [
    'camera', 'videoDevice', 'display', 'window', 'browser'
  ].includes(contextElement.type));
  const canMirrorContext = contextElement?.type === 'camera' || contextElement?.type === 'videoDevice';
  const canFitContext = Boolean(contextElement && 'fit' in contextElement);
  const canOpenSourceProperties = Boolean(contextElement && (
    contextElement.type === 'camera' || contextElement.type === 'display' ||
    contextElement.type === 'window' || contextElement.type === 'videoDevice' ||
    contextElement.type === 'audioInput' || contextElement.type === 'media' ||
    contextElement.type === 'scene' || contextElement.type === 'browser'
  ));
  const contextSubmenuOnLeft = contextMenu
    ? (dialogContentRef.current?.clientWidth || window.innerWidth) - contextMenu.x < 440
    : false;
  const cropPreviewElement = cropPreview
    ? draft.elements.find(element => element.id === cropPreview.elementId) || null
    : null;
  const menuButton = (
    label: string,
    action: () => void,
    options: { disabled?: boolean; destructive?: boolean } = {}
  ) => (
    <button
      key={label}
      type="button"
      role="menuitem"
      disabled={options.disabled}
      onClick={() => {
        action();
        setContextMenu(null);
      }}
      className={cn(
        'flex w-full items-center rounded px-2 py-1 text-left text-2xs hover:bg-accent disabled:pointer-events-none disabled:opacity-40',
        options.destructive && 'text-destructive'
      )}
    >
      {label}
    </button>
  );

  return (
    <Dialog open={Boolean(scene)} onOpenChange={next => !next && onClose()}>
      <DialogContent ref={dialogContentRef} className="h-[min(92vh,52rem)] max-w-[76rem]">
        <DialogHeader>
          <DialogTitle>Edit scene</DialogTitle>
          <DialogDescription>{draft.name}</DialogDescription>
        </DialogHeader>

        <div className="flex min-h-0 flex-1 flex-col gap-2 border-y border-border bg-background/40 px-3 py-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <Button size="xs" variant="secondary" onClick={() => addElement(createTextElement())}>
              Text
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createShapeElement())}>
              Shape
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createImageElement())}>
              Image
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createCameraElement())}>
              Camera
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createCaptureElement('display'))}>
              Display
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createCaptureElement('window'))}>
              Window
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createVideoDeviceElement())}>
              Video device
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createAudioInputElement())}>
              Audio in
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createMediaElement())}>
              Media
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createSceneSourceElement())}>
              Scene
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createBrowserElement())}>
              Browser
            </Button>
            <Button size="xs" variant="secondary" onClick={openNdiPicker}>
              NDI
            </Button>
            <Button size="xs" variant="secondary" onClick={() => addElement(createPresentationElement())}>
              Presentation
            </Button>
            <span className="mx-1 h-4 w-px bg-border" aria-hidden />
            <Button size="xs" variant="ghost" onClick={undo} disabled={historyIndex <= 0}>
              Undo
            </Button>
            <Button size="xs" variant="ghost" onClick={redo} disabled={historyIndex >= history.length - 1}>
              Redo
            </Button>
            <Button size="xs" variant="ghost" onClick={copySelected} disabled={!selected}>
              Copy
            </Button>
            <Button size="xs" variant="ghost" onClick={pasteClipboard} disabled={!clipboard}>
              Paste
            </Button>
            <Button
              size="xs"
              variant="ghost"
              onClick={groupSelection}
              disabled={selectedIds.length < 2}
              title="Group the selected layers (Shift/Ctrl-click to select several)"
            >
              Group
            </Button>
            <Button
              size="xs"
              variant="ghost"
              onClick={ungroupSelection}
              disabled={!selectedElements.some(element => element.groupId)}
            >
              Ungroup
            </Button>
            <span className="mx-1 h-4 w-px bg-border" aria-hidden />
            <label className="flex items-center gap-1.5 text-2xs text-muted-foreground">
              <Switch checked={snapEnabled} onCheckedChange={setSnapEnabled} aria-label="Snap to grid" />
              Snap
            </label>
            <div className="ml-auto flex items-center gap-1">
              <Button size="xs" variant="ghost" onClick={fitToView}>
                Fit
              </Button>
              {[0.25, 0.5, 0.75, 1].map(value => (
                <Button
                  key={value}
                  size="xs"
                  variant={zoom === value ? 'secondary' : 'ghost'}
                  onClick={() => setZoom(value)}
                >
                  {value * 100}%
                </Button>
              ))}
            </div>
          </div>

          {ndiOpen && (
            <div className="flex flex-wrap items-center gap-1.5 rounded-md border border-border bg-background/60 px-2 py-1.5">
              <span className="text-2xs font-medium text-muted-foreground">NDI source</span>
              <Select value={selectedNdiSource} onValueChange={setSelectedNdiSource}>
                <SelectTrigger className="h-7 min-w-[200px] text-2xs" aria-label="NDI source">
                  <SelectValue placeholder={ndiSources.length ? 'Choose an NDI source' : 'Discover sources first'} />
                </SelectTrigger>
                <SelectContent>
                  {ndiSources.map(source => (
                    <SelectItem key={source.name} value={source.name}>
                      {source.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <Button size="xs" variant="outline" disabled={ndiLoading} onClick={() => void discoverNdiSources()}>
                {ndiLoading ? 'Searching…' : 'Discover'}
              </Button>
              <Button
                size="xs"
                variant="secondary"
                disabled={!selectedNdiSource}
                onClick={() => addNdiSource(selectedNdiSource)}
              >
                Add NDI
              </Button>
              <Button size="xs" variant="ghost" onClick={() => setNdiOpen(false)}>
                Cancel
              </Button>
              {ndiError ? (
                <span className="text-2xs text-warning">{ndiError}</span>
              ) : (
                <span className="text-2xs text-muted-foreground">Video only; NDI audio is not routed.</span>
              )}
            </div>
          )}

          <div className="flex min-h-0 flex-1 gap-3">
            {/* Layers */}
            <div className="flex w-52 shrink-0 flex-col gap-1 overflow-y-auto rounded-md border border-border bg-card/60 p-1.5">
              <span className="field-label px-1">Layers</span>
              {ordered.map(element => (
                <div
                  key={element.id}
                  draggable
                  onDragStart={() => setLayerDragId(element.id)}
                  onDragOver={event => event.preventDefault()}
                  onDrop={event => {
                    event.preventDefault();
                    event.stopPropagation();
                    if (layerDragId && layerDragId !== element.id) reorderLayers(layerDragId, element.id);
                    setLayerDragId(null);
                  }}
                  onDragEnd={() => setLayerDragId(null)}
                  onClick={event => {
                    if (event.shiftKey || event.ctrlKey || event.metaKey) toggleSelection(element.id);
                    else selectSingle(element.id);
                  }}
                  className={cn(
                    'flex cursor-grab items-center gap-1 rounded-sm px-1.5 py-1 text-2xs',
                    selectedIds.includes(element.id)
                      ? 'bg-accent text-accent-foreground'
                      : 'hover:bg-accent/40'
                  )}
                >
                  <span className="min-w-0 flex-1 truncate">
                    {element.groupId ? '▣ ' : ''}{element.name}
                  </span>
                  <button
                    type="button"
                    className="text-muted-foreground hover:text-foreground"
                    onClick={event => {
                      event.stopPropagation();
                      patchElement(element.id, { visible: !element.visible });
                    }}
                    aria-label={element.visible ? 'Hide element' : 'Show element'}
                  >
                    {element.visible ? '◉' : '○'}
                  </button>
                  <button
                    type="button"
                    className="text-muted-foreground hover:text-foreground"
                    onClick={event => {
                      event.stopPropagation();
                      patchElement(element.id, { locked: !element.locked });
                    }}
                    aria-label={element.locked ? 'Unlock element' : 'Lock element'}
                  >
                    {element.locked ? '▣' : '▢'}
                  </button>
                </div>
              ))}
              {ordered.length === 0 && <p className="px-1 text-2xs text-muted-foreground">No elements yet.</p>}
            </div>

            {/* Stage */}
            <div ref={stageContainerRef} className="min-h-0 flex-1 overflow-auto rounded-md border border-border bg-[repeating-conic-gradient(#151519_0%_25%,#101014_0%_50%)] bg-[length:16px_16px] p-4">
              <div
                ref={stageRef}
                className="relative mx-auto"
                style={{ width: draft.canvas.width * zoom, height: draft.canvas.height * zoom }}
                onPointerDown={onStagePointerDown}
                onDoubleClick={onStageDoubleClick}
                onContextMenu={onStageContextMenu}
              >
                <SceneCanvas
                  scene={
                    editingTextElement
                      ? {
                          ...draft,
                          elements: draft.elements.map(element =>
                            element.id === editingTextElement.id
                              ? { ...element, visible: false }
                              : element
                          )
                        }
                      : draft
                  }
                  slide={slide}
                  theme={theme}
                  mediaList={mediaList}
                  countdownText={countdownText}
                  outputWidth={960}
                  outputHeight={540}
                  maxFps={20}
                  className="absolute inset-0"
                />

                {editingTextElement && editingTextElement.type === 'text' && (
                  <textarea
                    autoFocus
                    key={editingTextElement.id}
                    spellCheck={false}
                    aria-label="Edit static text on canvas"
                    value={editingTextElement.content}
                    onChange={event =>
                      patchElement(editingTextElement.id, { content: event.target.value }, false)
                    }
                    onBlur={() => setEditingTextId(null)}
                    onKeyDown={event => {
                      if (event.key === 'Escape') {
                        event.stopPropagation();
                        setEditingTextId(null);
                      }
                    }}
                    onPointerDown={event => event.stopPropagation()}
                    onDoubleClick={event => event.stopPropagation()}
                    onContextMenu={event => event.stopPropagation()}
                    className="absolute z-30 resize-none overflow-hidden outline-none"
                    style={{
                      left: editingTextElement.frame.x * zoom,
                      top: editingTextElement.frame.y * zoom,
                      width: editingTextElement.frame.width * zoom,
                      height: editingTextElement.frame.height * zoom,
                      color: editingTextElement.color,
                      fontFamily: editingTextElement.fontFamily,
                      fontSize: Math.max(12, editingTextElement.fontSize * zoom),
                      fontWeight: editingTextElement.fontWeight,
                      fontStyle: editingTextElement.italic ? 'italic' : 'normal',
                      lineHeight: editingTextElement.lineHeight,
                      letterSpacing: editingTextElement.letterSpacing * zoom,
                      textAlign: editingTextElement.align,
                      textTransform: editingTextElement.uppercase ? 'uppercase' : 'none',
                      padding: editingTextElement.padding * zoom,
                      background: 'rgba(8,8,12,0.18)',
                      border: '1px dashed rgba(96,165,250,0.9)',
                      boxSizing: 'border-box',
                      caretColor: '#93c5fd',
                      whiteSpace: 'pre-wrap'
                    }}
                  />
                )}

                {!editingTextElement &&
                  selectedElements
                    .filter(element => element.id !== selected?.id)
                    .map(element => (
                      <div
                        key={element.id}
                        className="pointer-events-none absolute border border-dashed border-live/60"
                        style={{
                          left: element.frame.x * zoom,
                          top: element.frame.y * zoom,
                          width: element.frame.width * zoom,
                          height: element.frame.height * zoom,
                          transform: element.frame.rotation
                            ? `rotate(${element.frame.rotation}deg)`
                            : undefined,
                          transformOrigin: 'center'
                        }}
                      />
                    ))}

                {selected && !editingTextElement && (
                  <div
                    className={`pointer-events-none absolute border ${
                      cropPreview ? 'border-amber-300' : 'border-live/80'
                    }`}
                    style={{
                      left: selected.frame.x * zoom,
                      top: selected.frame.y * zoom,
                      width: selected.frame.width * zoom,
                      height: selected.frame.height * zoom,
                      transform: selected.frame.rotation ? `rotate(${selected.frame.rotation}deg)` : undefined,
                      transformOrigin: 'center'
                    }}
                  >
                    {HANDLES.map(handle => (
                      <div
                        key={handle.id}
                        className="pointer-events-auto absolute h-2.5 w-2.5 -translate-x-1/2 -translate-y-1/2 rounded-[1px] border border-live bg-background"
                        style={{ left: `${handle.x * 100}%`, top: `${handle.y * 100}%`, cursor: handle.cursor }}
                        onPointerDown={event => onHandlePointerDown(event, handle.id)}
                        title={
                          canCropElement(selected)
                            ? 'Drag to resize · Alt-drag to crop'
                            : 'Drag to resize'
                        }
                      />
                    ))}
                    <div
                      className="pointer-events-auto absolute left-1/2 h-2.5 w-2.5 -translate-x-1/2 rounded-full border border-live bg-background"
                      style={{ top: -18, cursor: 'grab' }}
                      onPointerDown={event => onHandlePointerDown(event, 'rotate')}
                    />
                  </div>
                )}

                {cropPreview && cropPreviewElement && (() => {
                  const original = cropPreview.startFrame;
                  const current = cropPreviewElement.frame;
                  const originalRight = original.x + original.width;
                  const originalBottom = original.y + original.height;
                  const currentRight = current.x + current.width;
                  const currentBottom = current.y + current.height;
                  const strips = [
                    {
                      key: 'left',
                      left: 0,
                      top: 0,
                      width: Math.max(0, current.x - original.x),
                      height: original.height
                    },
                    {
                      key: 'right',
                      left: Math.max(0, currentRight - original.x),
                      top: 0,
                      width: Math.max(0, originalRight - currentRight),
                      height: original.height
                    },
                    {
                      key: 'top',
                      left: 0,
                      top: 0,
                      width: original.width,
                      height: Math.max(0, current.y - original.y)
                    },
                    {
                      key: 'bottom',
                      left: 0,
                      top: Math.max(0, currentBottom - original.y),
                      width: original.width,
                      height: Math.max(0, originalBottom - currentBottom)
                    }
                  ];
                  return (
                    <div
                      className="pointer-events-none absolute overflow-hidden"
                      style={{
                        left: original.x * zoom,
                        top: original.y * zoom,
                        width: original.width * zoom,
                        height: original.height * zoom,
                        transform: original.rotation ? `rotate(${original.rotation}deg)` : undefined,
                        transformOrigin: 'center'
                      }}
                    >
                      {strips
                        .filter(strip => strip.width > 0.01 || strip.height > 0.01)
                        .map(strip => (
                          <div
                            key={strip.key}
                            className="absolute border border-amber-300/80 bg-amber-400/30"
                            style={{
                              left: strip.left * zoom,
                              top: strip.top * zoom,
                              width: strip.width * zoom,
                              height: strip.height * zoom
                            }}
                          />
                        ))}
                    </div>
                  );
                })()}

                {guides.x !== undefined && (
                  <div className="pointer-events-none absolute inset-y-0 w-px bg-live/50" style={{ left: guides.x * zoom }} />
                )}
                {guides.y !== undefined && (
                  <div className="pointer-events-none absolute inset-x-0 h-px bg-live/50" style={{ top: guides.y * zoom }} />
                )}
                {marquee && (
                  <div
                    className="pointer-events-none absolute border border-live bg-live/15"
                    style={{
                      left: marquee.x * zoom,
                      top: marquee.y * zoom,
                      width: marquee.width * zoom,
                      height: marquee.height * zoom
                    }}
                  />
                )}
              </div>
            </div>

            {/* Properties */}
            <div className="flex w-64 shrink-0 flex-col gap-2 overflow-y-auto rounded-md border border-border bg-card/60 p-2">
              <span className="field-label">Canvas</span>
              <div className="grid grid-cols-4 gap-1">
                {[
                  { label: '16:9', width: 1920, height: 1080 },
                  { label: '9:16', width: 1080, height: 1920 },
                  { label: '1:1', width: 1080, height: 1080 },
                  { label: '4:3', width: 1440, height: 1080 }
                ].map((preset) => (
                  <Button
                    key={preset.label}
                    size="xs"
                    variant={
                      draft.canvas.width === preset.width && draft.canvas.height === preset.height
                        ? 'secondary'
                        : 'ghost'
                    }
                    onClick={() => setCanvasSize(preset.width, preset.height)}
                    title={`${preset.width} × ${preset.height}`}
                  >
                    {preset.label}
                  </Button>
                ))}
              </div>
              <div className="grid grid-cols-2 gap-1.5">
                <Field label="W">
                  <Input
                    type="number"
                    value={draft.canvas.width}
                    onChange={(event) => setCanvasSize(Number(event.target.value), draft.canvas.height)}
                    className="h-7 text-2xs"
                  />
                </Field>
                <Field label="H">
                  <Input
                    type="number"
                    value={draft.canvas.height}
                    onChange={(event) => setCanvasSize(draft.canvas.width, Number(event.target.value))}
                    className="h-7 text-2xs"
                  />
                </Field>
              </div>
              <span className="field-label">Properties</span>
              {!selected && <p className="text-2xs text-muted-foreground">Select an element on the canvas.</p>}
              {selected && (
                <>
                  <Field label="Name">
                    <Input
                      value={selected.name}
                      onChange={event => patchElement(selected.id, { name: event.target.value }, false)}
                      className="h-7 text-2xs"
                    />
                  </Field>
                  <div className="grid grid-cols-2 gap-1.5">
                    {(['x', 'y', 'width', 'height'] as const).map(key => (
                      <Field key={key} label={key === 'width' ? 'W' : key === 'height' ? 'H' : key.toUpperCase()}>
                        <Input
                          type="number"
                          value={Math.round(selected.frame[key])}
                          onChange={event => patchFrame(selected.id, { [key]: Number(event.target.value) } as Partial<SceneFrame>)}
                          className="h-7 text-2xs"
                        />
                      </Field>
                    ))}
                  </div>
                  <div className="flex flex-col gap-1">
                    <Label>Align to canvas</Label>
                    <div className="grid grid-cols-3 gap-1">
                      {([
                        ['left', 'Left'],
                        ['center', 'Center'],
                        ['right', 'Right'],
                        ['top', 'Top'],
                        ['middle', 'Middle'],
                        ['bottom', 'Bottom']
                      ] as const).map(([edge, label]) => (
                        <Button
                          key={edge}
                          size="xs"
                          variant="secondary"
                          onClick={() => patchFrame(selected.id, alignFrame(selected.frame, draft.canvas, edge))}
                        >
                          {label}
                        </Button>
                      ))}
                    </div>
                  </div>
                  <div className="grid grid-cols-2 gap-1.5">
                    <Field label="Rotation">
                      <Input
                        type="number"
                        value={selected.frame.rotation || 0}
                        onChange={event => patchFrame(selected.id, { rotation: Number(event.target.value) })}
                        className="h-7 text-2xs"
                      />
                    </Field>
                    <Field label="Opacity">
                      <Input
                        type="number"
                        min={0}
                        max={100}
                        value={Math.round((selected.frame.opacity ?? 1) * 100)}
                        onChange={event => patchFrame(selected.id, { opacity: Number(event.target.value) / 100 })}
                        className="h-7 text-2xs"
                      />
                    </Field>
                  </div>

                  {selected.type === 'text' && (
                    <TextProperties
                      element={selected}
                      onChange={patch => patchElement(selected.id, patch, false)}
                    />
                  )}
                  {selected.type === 'shape' && (
                    <ShapeProperties element={selected} onChange={patch => patchElement(selected.id, patch, false)} />
                  )}
                  {selected.type === 'image' && (
                    <ImageProperties
                      element={selected}
                      mediaList={mediaList}
                      onChange={patch => patchElement(selected.id, patch, false)}
                    />
                  )}
                  {selected.type === 'presentation' && (
                    <PresentationProperties
                      element={selected}
                      onChange={patch => patchElement(selected.id, patch as Partial<SceneElement>, false)}
                    />
                  )}
                  <AnimationProperties
                    label="Element animation"
                    value={selected.animation}
                    onChange={animation => patchElement(selected.id, { animation }, false)}
                  />

                  {selectedGroup && (
                    <div className="space-y-1.5 rounded-md border border-border bg-background/40 p-2">
                      <Field label="Group name">
                        <Input
                          value={selectedGroup.name}
                          onChange={event => patchGroup(selectedGroup.id, { name: event.target.value })}
                          className="h-7 text-2xs"
                        />
                      </Field>
                      <p className="text-2xs text-muted-foreground">
                        {draft.elements.filter(element => element.groupId === selectedGroup.id).length} elements ·
                        drag any member to move the group.
                      </p>
                      <AnimationProperties
                        label="Group animation"
                        value={selectedGroup.animation}
                        onChange={animation => patchGroup(selectedGroup.id, { animation })}
                      />
                    </div>
                  )}

                  <div className="mt-auto flex flex-wrap gap-1 pt-2">
                    <Button size="xs" variant="ghost" onClick={() => reorderElement(selected.id, 'up')}>
                      Raise
                    </Button>
                    <Button size="xs" variant="ghost" onClick={() => reorderElement(selected.id, 'down')}>
                      Lower
                    </Button>
                    <Button size="xs" variant="ghost" onClick={() => duplicateElement(selected)}>
                      Duplicate
                    </Button>
                    <Button size="xs" variant="ghost" className="text-destructive" onClick={() => removeElement(selected.id)}>
                      Delete
                    </Button>
                  </div>
                </>
              )}
            </div>
          </div>
        </div>

        <DialogFooter className="justify-between gap-3">
          <p className="text-2xs text-muted-foreground">
            Drag to move · Shift/Ctrl-click or drag on empty canvas to multi-select · Group selected · Alt-drag a handle to crop · right-click for actions
          </p>
          <div className="flex gap-2">
            <Button variant="ghost" size="sm" onClick={onClose}>
              Cancel
            </Button>
            <Button size="sm" onClick={save}>
              Save scene
            </Button>
          </div>
        </DialogFooter>
        {contextMenu && (
          <>
            <div
              className="absolute inset-0 z-[80]"
              onPointerDown={() => setContextMenu(null)}
              onContextMenu={event => {
                event.preventDefault();
                setContextMenu(null);
              }}
            />
            <div
              role="menu"
              aria-label="Scene canvas actions"
              className="absolute z-[81] min-w-[13.5rem] overflow-hidden rounded-md border border-border bg-popover p-1 text-popover-foreground shadow-xl"
              style={{ left: contextMenu.x, top: contextMenu.y }}
              onPointerDown={event => event.stopPropagation()}
              onContextMenu={event => event.preventDefault()}
            >
              {contextElement ? (
                <>
                  <div className="truncate px-2 py-1 text-2xs text-muted-foreground">
                    {contextElement.name}
                  </div>
                  {canFlipContext && (
                    <div
                      className="relative"
                      onMouseEnter={() => setContextSubmenu('transform')}
                    >
                      <button
                        type="button"
                        role="menuitem"
                        aria-haspopup="menu"
                        aria-expanded={contextSubmenu === 'transform'}
                        onClick={() => setContextSubmenu(contextSubmenu === 'transform' ? null : 'transform')}
                        className="flex w-full items-center justify-between rounded px-2 py-1 text-left text-2xs hover:bg-accent"
                      >
                        <span>Transform</span>
                        <span aria-hidden>▸</span>
                      </button>
                      {contextSubmenu === 'transform' && (
                        <div
                          role="menu"
                          aria-label="Source transform"
                          className={cn(
                            'absolute top-0 z-[82] min-w-[12.5rem] rounded-md border border-border bg-popover p-1 text-popover-foreground shadow-xl',
                            contextSubmenuOnLeft ? 'right-full mr-1' : 'left-full ml-1'
                          )}
                        >
                          {canMirrorContext && menuButton(
                            `${contextElement.type === 'camera' || contextElement.type === 'videoDevice' ? 'Flip horizontally (mirror)' : 'Flip horizontally'}`,
                            () => patchElement(contextElement.id, {
                              mirror: !('mirror' in contextElement && contextElement.mirror)
                            } as Partial<SceneElement>, false)
                          )}
                          {menuButton(
                            `Flip vertically${contextElement.flipVertical ? '  ✓' : ''}`,
                            () => patchElement(contextElement.id, { flipVertical: !contextElement.flipVertical }, false)
                          )}
                          {canFitContext && 'fit' in contextElement && (
                            <>
                              <div className="my-1 h-px bg-border" />
                              <div className="px-2 py-1 text-2xs text-muted-foreground">Fit</div>
                              {menuButton(
                                `Contain${contextElement.fit === 'contain' ? '  ✓' : ''}`,
                                () => patchElement(contextElement.id, { fit: 'contain' } as Partial<SceneElement>, false)
                              )}
                              {menuButton(
                                `Cover${contextElement.fit === 'cover' ? '  ✓' : ''}`,
                                () => patchElement(contextElement.id, { fit: 'cover' } as Partial<SceneElement>, false)
                              )}
                            </>
                          )}
                        </div>
                      )}
                    </div>
                  )}
                  {canOpenSourceProperties && menuButton('Source properties…', () => setSourceDialogId(contextElement.id))}
                  {(canFlipContext || canOpenSourceProperties) && <div className="my-1 h-px bg-border" />}
                  {contextElement.type === 'text' && !contextElement.binding &&
                    menuButton('Edit text', () => {
                      selectSingle(contextElement.id);
                      setEditingTextId(contextElement.id);
                    })}
                  {menuButton('Cut', cutSelected)}
                  {menuButton('Copy', copySelected)}
                  {menuButton('Paste', pasteClipboard, { disabled: !clipboard })}
                  {menuButton('Duplicate', () => duplicateElement(contextElement))}
                  <div className="my-1 h-px bg-border" />
                  {menuButton('Group selected', groupSelection, { disabled: selectedIds.length < 2 })}
                  {menuButton('Ungroup', ungroupSelection, { disabled: !contextElement.groupId })}
                  <div className="my-1 h-px bg-border" />
                  {menuButton('Bring forward', () => reorderElement(contextElement.id, 'up'))}
                  {menuButton('Send backward', () => reorderElement(contextElement.id, 'down'))}
                  {menuButton(contextElement.locked ? 'Unlock' : 'Lock', () =>
                    patchElement(contextElement.id, { locked: !contextElement.locked })
                  )}
                  {menuButton(contextElement.visible ? 'Hide' : 'Show', () =>
                    patchElement(contextElement.id, { visible: !contextElement.visible })
                  )}
                  <div className="my-1 h-px bg-border" />
                  {menuButton(
                    'Delete',
                    () => {
                      const ids = selectedIds.length > 0 ? selectedIds : [contextElement.id];
                      apply({
                        ...draft,
                        elements: draft.elements.filter(element => !ids.includes(element.id))
                      });
                      selectSingle(null);
                    },
                    { destructive: true }
                  )}
                </>
              ) : (
                <>
                  <div className="px-2 py-1 text-2xs text-muted-foreground">Canvas</div>
                  {menuButton('Paste', pasteClipboard, { disabled: !clipboard })}
                  {menuButton('Select all', () => {
                    const allIds = draft.elements.map(element => element.id);
                    setSelectedIds(allIds);
                    setSelectedId(allIds[allIds.length - 1] || null);
                  })}
                  <div className="my-1 h-px bg-border" />
                  {menuButton('Add text', () => addElement(createTextElement()))}
                  {menuButton('Add shape', () => addElement(createShapeElement()))}
                  {menuButton('Add image', () => addElement(createImageElement()))}
                  <div className="my-1 h-px bg-border" />
                  {menuButton('Fit to view', fitToView)}
                </>
              )}
            </div>
          </>
        )}
        {sourceDialogElement && (sourceDialogElement.type === 'camera' ||
          sourceDialogElement.type === 'display' || sourceDialogElement.type === 'window' ||
          sourceDialogElement.type === 'videoDevice' || sourceDialogElement.type === 'audioInput' ||
          sourceDialogElement.type === 'media' || sourceDialogElement.type === 'scene' ||
          sourceDialogElement.type === 'browser') && (
          <>
            <div
              className="absolute inset-0 z-[85] bg-black/30"
              onPointerDown={() => setSourceDialogId(null)}
            />
            <div
              role="dialog"
              aria-label="Source properties"
              className="absolute left-1/2 top-1/2 z-[86] max-h-[85%] w-[22rem] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-md border border-border bg-card p-3 text-card-foreground shadow-2xl"
              onPointerDown={event => event.stopPropagation()}
            >
              <div className="mb-2 flex items-center justify-between gap-2">
                <span className="field-label">Source properties — {sourceDialogElement.name}</span>
                <Button size="xs" variant="ghost" onClick={() => setSourceDialogId(null)}>Done</Button>
              </div>
              {sourceDialogElement.type === 'camera' ? (
                <div className="flex flex-col gap-2">
                  <CameraProperties
                    element={sourceDialogElement}
                    onChange={patch => patchElement(sourceDialogElement.id, patch, false)}
                  />
                </div>
              ) : (
                <div className="flex flex-col gap-2">
                  <SourceProperties
                    element={sourceDialogElement as SourceElement}
                    mediaList={mediaList}
                    currentSceneId={scene.id}
                    onChange={patch => patchElement(sourceDialogElement.id, patch as Partial<SceneElement>, false)}
                  />
                </div>
              )}
            </div>
          </>
        )}
      </DialogContent>
    </Dialog>
  );
};


type SourceElement =
  | CaptureElement
  | VideoDeviceElement
  | AudioInputElement
  | MediaElement
  | SceneSourceElement
  | BrowserElement;

const SourceProperties: React.FC<{
  element: SourceElement;
  currentSceneId: string;
  mediaList: MediaAsset[];
  onChange: (patch: Partial<SourceElement>) => void;
}> = ({ element, currentSceneId, mediaList, onChange }) => {
  const library = useSceneLibrary();
  const [desktopSources, setDesktopSources] = React.useState<{ id: string; name: string; type: string }[]>([]);
  const [devices, setDevices] = React.useState<MediaDeviceInfo[]>([]);

  React.useEffect(() => {
    let cancelled = false;
    if (element.type === 'display' || element.type === 'window') {
      void listDesktopSources(element.type === 'window' ? 'window' : 'screen').then(sources => {
        if (!cancelled) setDesktopSources(sources);
      });
    } else if (element.type === 'videoDevice' || element.type === 'audioInput') {
      const loader = element.type === 'videoDevice' ? listVideoDevices : listAudioDevices;
      void loader().then(list => {
        if (!cancelled) setDevices(list);
      });
    }
    return () => {
      cancelled = true;
    };
  }, [element.type]);

  if (element.type === 'display' || element.type === 'window') {
    return (
      <>
        <Field
          label={element.type === 'display' ? 'Display' : 'Window'}
          hint={desktopSources.length === 0 ? 'No sources found yet — open the editor on the operator machine.' : undefined}
        >
          <Select
            value={element.sourceId || 'none'}
            onValueChange={value =>
              onChange({
                sourceId: value === 'none' ? '' : value,
                sourceName: desktopSources.find(source => source.id === value)?.name || ''
              } as Partial<SourceElement>)
            }
          >
            <SelectTrigger className="h-7 text-2xs" aria-label="Capture source">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="none">Choose a source…</SelectItem>
              {desktopSources.map(source => (
                <SelectItem key={source.id} value={source.id}>
                  {source.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>
        <Field label="Fit">
          <Select value={element.fit} onValueChange={value => onChange({ fit: value as 'cover' | 'contain' } as Partial<SourceElement>)}>
            <SelectTrigger className="h-7 text-2xs" aria-label="Capture fit">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="cover">Cover</SelectItem>
              <SelectItem value="contain">Contain</SelectItem>
            </SelectContent>
          </Select>
        </Field>
      </>
    );
  }

  if (element.type === 'videoDevice' || element.type === 'audioInput') {
    return (
      <>
        <Field
          label="Device"
          hint={element.type === 'audioInput' ? 'Audio sources are mixed into the stream.' : undefined}
        >
          <Select
            value={element.deviceId || 'default'}
            onValueChange={value => onChange({ deviceId: value === 'default' ? '' : value } as Partial<SourceElement>)}
          >
            <SelectTrigger className="h-7 text-2xs" aria-label="Capture device">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="default">System default</SelectItem>
              {devices.map(device => (
                <SelectItem key={device.deviceId} value={device.deviceId}>
                  {device.label || 'Device'}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </Field>
        {element.type === 'videoDevice' && (
          <>
            <Field label="Fit">
              <Select
                value={element.fit}
                onValueChange={value => onChange({ fit: value as 'cover' | 'contain' } as Partial<SourceElement>)}
              >
                <SelectTrigger className="h-7 text-2xs" aria-label="Video capture fit">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="contain">Contain (whole frame)</SelectItem>
                  <SelectItem value="cover">Cover (fill, crop edges)</SelectItem>
                </SelectContent>
              </Select>
            </Field>
            <div className="flex items-center justify-between">
              <Label className="text-2xs">Mirror</Label>
              <Switch
                checked={element.mirror}
                onCheckedChange={mirror => onChange({ mirror } as Partial<SourceElement>)}
                aria-label="Mirror video capture"
              />
            </div>
            <div className="flex items-center justify-between">
              <Label className="text-2xs">Flip vertically</Label>
              <Switch
                checked={element.flipVertical === true}
                onCheckedChange={flipVertical => onChange({ flipVertical } as Partial<SourceElement>)}
                aria-label="Flip video capture vertically"
              />
            </div>
          </>
        )}
      </>
    );
  }

  if (element.type === 'media') {
    const videos = mediaList.filter(asset => asset.type === 'video');
    return (
      <>
        {videos.length > 0 && (
          <Field label="Media library">
            <Select
              value={element.assetId || 'none'}
              onValueChange={value => onChange({ assetId: value === 'none' ? undefined : value, src: '' } as Partial<SourceElement>)}
            >
              <SelectTrigger className="h-7 text-2xs" aria-label="Media asset">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="none">Choose a video…</SelectItem>
                {videos.map(asset => (
                  <SelectItem key={asset.id} value={asset.id}>
                    {asset.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>
        )}
        <Field label="Media URL" hint="A file URL or data URL, used when no library asset is chosen.">
          <Input value={element.src} onChange={event => onChange({ src: event.target.value })} className="h-7 text-2xs" />
        </Field>
        <Field label="Fit">
          <Select value={element.fit} onValueChange={value => onChange({ fit: value as 'cover' | 'contain' } as Partial<SourceElement>)}>
            <SelectTrigger className="h-7 text-2xs" aria-label="Media fit">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="cover">Cover</SelectItem>
              <SelectItem value="contain">Contain</SelectItem>
            </SelectContent>
          </Select>
        </Field>
        <div className="flex items-center justify-between">
          <Label className="text-2xs">Loop</Label>
          <Switch checked={element.loop} onCheckedChange={loop => onChange({ loop } as Partial<SourceElement>)} aria-label="Loop media" />
        </div>
        <div className="rounded-md border border-border bg-background/40 p-2">
          <div className="flex items-center justify-between gap-2">
            <div className="min-w-0">
              <Label className="text-2xs">Media audio</Label>
              <p className="mt-0.5 text-2xs text-muted-foreground">
                Send this media's sound to the broadcast. Preview stays silent.
              </p>
            </div>
            <Switch
              checked={element.audioEnabled}
              onCheckedChange={audioEnabled =>
                onChange({ audioEnabled } as Partial<SourceElement>)
              }
              aria-label="Media audio"
            />
          </div>
          {element.audioEnabled && (
            <div className="mt-2">
              <Field
                label="Volume"
                action={
                  <span className="tabular text-2xs text-muted-foreground">
                    {Math.round(element.volume * 100)}%
                  </span>
                }
              >
                <Slider
                  value={[element.volume * 100]}
                  min={0}
                  max={100}
                  step={1}
                  onValueChange={([volume]) =>
                    onChange({ volume: volume / 100 } as Partial<SourceElement>)
                  }
                  aria-label="Media volume"
                />
              </Field>
            </div>
          )}
        </div>
      </>
    );
  }

  if (element.type === 'scene') {
    return (
      <Field label="Scene" hint="Draws another scene inside this frame.">
        <Select
          value={element.sceneId || 'none'}
          onValueChange={value => onChange({ sceneId: value === 'none' ? '' : value } as Partial<SourceElement>)}
        >
          <SelectTrigger className="h-7 text-2xs" aria-label="Nested scene">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="none">Choose a scene…</SelectItem>
            {library.scenes
              .filter(scene => scene.id !== currentSceneId)
              .map(scene => (
                <SelectItem key={scene.id} value={scene.id}>
                  {scene.name}
                </SelectItem>
              ))}
          </SelectContent>
        </Select>
      </Field>
    );
  }

  if (element.type === 'browser') {
    return (
      <>
        <Field label="URL" hint="Rendered by an embedded browser and copied into the canvas.">
          <Input value={element.url} onChange={event => onChange({ url: event.target.value })} className="h-7 text-2xs" />
        </Field>
        <Field label="Frame rate" hint="Page capture rate in frames per second (1–60).">
          <Input
            type="number"
            min={1}
            max={60}
            step={1}
            value={element.frameRate ?? 30}
            onChange={event =>
              onChange({ frameRate: Math.max(1, Math.min(60, Number(event.target.value) || 30)) })
            }
            className="tabular h-7 text-2xs"
          />
        </Field>
        <div className="flex items-center justify-between">
          <Label className="text-2xs">Flip vertically</Label>
          <Switch
            checked={element.flipVertical === true}
            onCheckedChange={flipVertical => onChange({ flipVertical } as Partial<SourceElement>)}
            aria-label={/^ndi:\/\//i.test(element.url) ? 'Flip NDI vertically' : 'Flip browser vertically'}
          />
        </div>
      </>
    );
  }

  return null;
};

const PresentationProperties: React.FC<{
  element: PresentationElement;
  onChange: (patch: Partial<PresentationElement>) => void;
}> = ({ element, onChange }) => (
  <>
    <Field label="Fit">
      <Select value={element.fit} onValueChange={value => onChange({ fit: value as PresentationElement['fit'] })}>
        <SelectTrigger className="h-7 text-2xs" aria-label="Presentation fit">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="contain">Contain</SelectItem>
          <SelectItem value="cover">Cover</SelectItem>
        </SelectContent>
      </Select>
    </Field>
    <div className="flex items-center justify-between">
      <Label className="text-2xs">Slide background</Label>
      <Switch
        checked={element.showBackground}
        onCheckedChange={showBackground => onChange({ showBackground })}
        aria-label="Show slide background"
      />
    </div>
  </>
);
const ANIMATION_PRESETS: { id: ElementAnimation['preset']; label: string }[] = [
  { id: 'none', label: 'None' },
  { id: 'fade-in', label: 'Fade in' },
  { id: 'slide-in-left', label: 'Slide in from left' },
  { id: 'slide-in-right', label: 'Slide in from right' },
  { id: 'slide-up', label: 'Slide up' },
  { id: 'slide-down', label: 'Slide down' },
  { id: 'zoom-in', label: 'Zoom in' },
  { id: 'pulse', label: 'Pulse (loop)' },
  { id: 'float', label: 'Float (loop)' },
  { id: 'spin', label: 'Spin (loop)' },
  { id: 'shake', label: 'Shake (loop)' }
];

const AnimationProperties: React.FC<{
  label: string;
  value?: ElementAnimation;
  onChange: (animation: ElementAnimation | undefined) => void;
}> = ({ label, value, onChange }) => {
  const animation: ElementAnimation = value || {
    preset: 'none',
    durationMs: 600,
    delayMs: 0,
    loop: false,
    easing: 'ease-out'
  };
  const update = (patch: Partial<ElementAnimation>) => {
    const next = { ...animation, ...patch };
    onChange(next.preset === 'none' ? undefined : next);
  };
  return (
    <div className="space-y-1.5 rounded-md border border-border bg-background/40 p-2">
      <span className="field-label">{label}</span>
      <Field label="Preset">
        <Select value={animation.preset} onValueChange={preset => update({ preset: preset as ElementAnimation['preset'] })}>
          <SelectTrigger className="h-7 text-2xs" aria-label={`${label} preset`}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {ANIMATION_PRESETS.map(preset => (
              <SelectItem key={preset.id} value={preset.id}>
                {preset.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </Field>
      {animation.preset !== 'none' && (
        <>
          <div className="grid grid-cols-2 gap-1.5">
            <Field label="Duration ms">
              <Input
                type="number"
                min={50}
                max={60000}
                step={50}
                value={animation.durationMs}
                onChange={event =>
                  update({ durationMs: Math.max(50, Number(event.target.value) || 600) })
                }
                className="h-7 text-2xs"
              />
            </Field>
            <Field label="Delay ms">
              <Input
                type="number"
                min={0}
                max={60000}
                step={50}
                value={animation.delayMs}
                onChange={event => update({ delayMs: Math.max(0, Number(event.target.value) || 0) })}
                className="h-7 text-2xs"
              />
            </Field>
          </div>
          <Field label="Easing">
            <Select
              value={animation.easing || 'ease-out'}
              onValueChange={easing => update({ easing: easing as ElementAnimation['easing'] })}
            >
              <SelectTrigger className="h-7 text-2xs" aria-label={`${label} easing`}>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="ease-out">Ease out</SelectItem>
                <SelectItem value="ease-in-out">Ease in-out</SelectItem>
                <SelectItem value="linear">Linear</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          <div className="flex items-center justify-between">
            <Label className="text-2xs">Loop</Label>
            <Switch
              checked={animation.loop}
              onCheckedChange={loop => update({ loop })}
              aria-label={`${label} loop`}
            />
          </div>
        </>
      )}
    </div>
  );
};

const TextProperties: React.FC<{ element: TextElement; onChange: (patch: Partial<TextElement>) => void }> = ({
  element,
  onChange
}) => {
  const { fonts, uploadFontFile } = useFontLibrary();
  const fontInputRef = React.useRef<HTMLInputElement>(null);
  const families = [...new Set([...fonts.map(font => font.family), ...SYSTEM_FONTS])];
  return (
  <>
    <Field label="Font">
      <Select value={element.fontFamily} onValueChange={value => onChange({ fontFamily: value })}>
        <SelectTrigger className="h-7 text-2xs" aria-label="Font family">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {families.map(family => (
            <SelectItem key={family} value={family}>
              {family}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </Field>
    <input
      ref={fontInputRef}
      type="file"
      accept=".ttf,.otf,.woff,.woff2"
      className="hidden"
      onChange={async event => {
        const file = event.target.files?.[0];
        if (!file) return;
        const font = await uploadFontFile(file);
        if (font) onChange({ fontFamily: font.family });
        event.target.value = '';
      }}
    />
    <Button size="xs" variant="ghost" onClick={() => fontInputRef.current?.click()}>
      Upload font…
    </Button>
    <Field label="Binding" hint="Take the text from the live presentation.">
      <Select
        value={element.binding || 'none'}
        onValueChange={value => onChange({ binding: value === 'none' ? null : (value as TextElement['binding']) })}
      >
        <SelectTrigger className="h-7 text-2xs" aria-label="Text binding">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="none">Static text</SelectItem>
          <SelectItem value="slide.content">Slide content</SelectItem>
          <SelectItem value="slide.title">Slide title</SelectItem>
          <SelectItem value="slide.subtitle">Slide subtitle</SelectItem>
          <SelectItem value="slide.reference">Scripture reference</SelectItem>
          <SelectItem value="theme.name">Theme name</SelectItem>
          <SelectItem value="countdown.text">Countdown</SelectItem>
        </SelectContent>
      </Select>
    </Field>
    {!element.binding && (
      <Field label="Text">
        <Input value={element.content} onChange={event => onChange({ content: event.target.value })} className="h-7 text-2xs" />
      </Field>
    )}
    <div className="grid grid-cols-2 gap-1.5">
      <Field label="Size">
        <Input
          type="number"
          value={element.fontSize}
          onChange={event => onChange({ fontSize: Number(event.target.value) })}
          className="h-7 text-2xs"
        />
      </Field>
      <Field label="Weight">
        <Select value={element.fontWeight} onValueChange={value => onChange({ fontWeight: value })}>
          <SelectTrigger className="h-7 text-2xs" aria-label="Font weight">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="400">Regular</SelectItem>
            <SelectItem value="500">Medium</SelectItem>
            <SelectItem value="600">Semibold</SelectItem>
            <SelectItem value="700">Bold</SelectItem>
          </SelectContent>
        </Select>
      </Field>
    </div>
    <Field label="Colour">
      <Input type="color" value={element.color} onChange={event => onChange({ color: event.target.value })} className="h-7 w-full p-1" />
    </Field>
    <Field label="Align">
      <Select value={element.align} onValueChange={value => onChange({ align: value as TextElement['align'] })}>
        <SelectTrigger className="h-7 text-2xs" aria-label="Text alignment">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="left">Left</SelectItem>
          <SelectItem value="center">Center</SelectItem>
          <SelectItem value="right">Right</SelectItem>
        </SelectContent>
      </Select>
    </Field>
    <Field label="Line height" action={<span className="tabular text-2xs text-muted-foreground">{element.lineHeight.toFixed(2)}</span>}>
      <Slider
        value={[element.lineHeight * 100]}
        min={90}
        max={180}
        step={5}
        onValueChange={([value]) => onChange({ lineHeight: value / 100 })}
        aria-label="Line height"
      />
    </Field>
    <div className="flex items-center justify-between">
      <Label className="text-2xs">Shadow</Label>
      <Switch checked={element.shadow} onCheckedChange={shadow => onChange({ shadow })} aria-label="Text shadow" />
    </div>
  </>
  );
};

const ShapeProperties: React.FC<{ element: ShapeElement; onChange: (patch: Partial<ShapeElement>) => void }> = ({
  element,
  onChange
}) => {
  const fillType = element.fillType || 'solid';
  return (
    <>
      <Field label="Kind">
        <Select value={element.kind} onValueChange={value => onChange({ kind: value as ShapeElement['kind'] })}>
          <SelectTrigger className="h-7 text-2xs" aria-label="Shape kind">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="rect">Rectangle</SelectItem>
            <SelectItem value="circle">Circle</SelectItem>
          </SelectContent>
        </Select>
      </Field>
      <Field label="Fill type">
        <Select
          value={fillType}
          onValueChange={value => onChange({ fillType: value as ShapeElement['fillType'] })}
        >
          <SelectTrigger className="h-7 text-2xs" aria-label="Shape fill type">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="solid">Solid colour</SelectItem>
            <SelectItem value="linear">Linear gradient</SelectItem>
            <SelectItem value="radial">Radial gradient</SelectItem>
          </SelectContent>
        </Select>
      </Field>
      {fillType === 'solid' ? (
        <Field label="Fill">
          <Input
            type="color"
            value={element.fill.startsWith('#') ? element.fill : '#101014'}
            onChange={event => onChange({ fill: event.target.value })}
            className="h-7 w-full p-1"
          />
        </Field>
      ) : (
        <>
          <div className="grid grid-cols-2 gap-1.5">
            <Field label="From">
              <Input
                type="color"
                value={element.gradientFrom || '#6366f1'}
                onChange={event => onChange({ gradientFrom: event.target.value })}
                className="h-7 w-full p-1"
              />
            </Field>
            <Field label="To">
              <Input
                type="color"
                value={element.gradientTo || '#111827'}
                onChange={event => onChange({ gradientTo: event.target.value })}
                className="h-7 w-full p-1"
              />
            </Field>
          </div>
          {fillType === 'linear' && (
            <Field
              label="Angle"
              action={
                <span className="tabular text-2xs text-muted-foreground">
                  {Math.round(element.gradientAngle ?? 90)}°
                </span>
              }
            >
              <Slider
                value={[element.gradientAngle ?? 90]}
                min={0}
                max={360}
                step={1}
                onValueChange={([value]) => onChange({ gradientAngle: value })}
                aria-label="Gradient angle"
              />
            </Field>
          )}
        </>
      )}
      <Field label="Radius">
        <Input type="number" value={element.radius} onChange={event => onChange({ radius: Number(event.target.value) })} className="h-7 text-2xs" />
      </Field>
      <Field
        label="Fill opacity"
        action={
          <span className="tabular text-2xs text-muted-foreground">
            {Math.round((element.fillOpacity ?? 1) * 100)}%
          </span>
        }
      >
        <Slider
          value={[(element.fillOpacity ?? 1) * 100]}
          min={0}
          max={100}
          step={1}
          onValueChange={([value]) => onChange({ fillOpacity: value / 100 })}
          aria-label="Shape fill opacity"
        />
      </Field>
      <Field
        label="Blur"
        action={
          <span className="tabular text-2xs text-muted-foreground">
            {Math.round(element.blur ?? 0)}px
          </span>
        }
      >
        <Slider
          value={[Math.min(80, Math.max(0, element.blur ?? 0))]}
          min={0}
          max={80}
          step={1}
          onValueChange={([value]) => onChange({ blur: value })}
          aria-label="Shape blur"
        />
      </Field>
    </>
  );
};

const ImageProperties: React.FC<{
  element: ImageElement;
  mediaList: MediaAsset[];
  onChange: (patch: Partial<ImageElement>) => void;
}> = ({ element, mediaList, onChange }) => {
  const images = mediaList.filter(asset => asset.type === 'image' || asset.type === 'logo');
  return (
  <>
    {images.length > 0 && (
      <Field label="Media library">
        <Select
          value={element.assetId || 'none'}
          onValueChange={value => onChange({ assetId: value === 'none' ? undefined : value, src: '' })}
        >
          <SelectTrigger className="h-7 text-2xs" aria-label="Image asset">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="none">Choose an image…</SelectItem>
            {images.map(asset => (
              <SelectItem key={asset.id} value={asset.id}>
                {asset.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </Field>
    )}
    <Field label="Image URL" hint="Paste a URL or data URL from the media library.">
      <Input value={element.src} onChange={event => onChange({ src: event.target.value })} className="h-7 text-2xs" />
    </Field>
    <Field label="Fit">
      <Select value={element.fit} onValueChange={value => onChange({ fit: value as ImageElement['fit'] })}>
        <SelectTrigger className="h-7 text-2xs" aria-label="Image fit">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="cover">Cover</SelectItem>
          <SelectItem value="contain">Contain</SelectItem>
        </SelectContent>
      </Select>
    </Field>
    <Field
      label="Blur"
      action={
        <span className="tabular text-2xs text-muted-foreground">
          {Math.round(element.blur ?? 0)}px
        </span>
      }
    >
      <Slider
        value={[Math.min(40, Math.max(0, element.blur ?? 0))]}
        min={0}
        max={40}
        step={1}
        onValueChange={([value]) => onChange({ blur: value })}
        aria-label="Image blur"
      />
    </Field>
  </>
  );
};

const CameraProperties: React.FC<{ element: CameraElement; onChange: (patch: Partial<CameraElement>) => void }> = ({
  element,
  onChange
}) => (
  <>
    <Field label="Fit">
      <Select value={element.fit} onValueChange={value => onChange({ fit: value as CameraElement['fit'] })}>
        <SelectTrigger className="h-7 text-2xs" aria-label="Camera fit">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="cover">Cover</SelectItem>
          <SelectItem value="contain">Contain</SelectItem>
        </SelectContent>
      </Select>
    </Field>
    <div className="flex items-center justify-between">
      <Label className="text-2xs">Mirror</Label>
      <Switch checked={element.mirror} onCheckedChange={mirror => onChange({ mirror })} aria-label="Mirror camera" />
    </div>
    <div className="flex items-center justify-between">
      <Label className="text-2xs">Flip vertically</Label>
      <Switch
        checked={element.flipVertical === true}
        onCheckedChange={flipVertical => onChange({ flipVertical })}
        aria-label="Flip camera vertically"
      />
    </div>
  </>
);

import type { DraftFile } from "./DraftAttachments";

class AttachmentDraft {
  private snapshot: DraftFile[] = [];
  private readonly listeners = new Set<() => void>();
  private sequence = 0;
  conversationId?: string;
  discarded = false;

  getSnapshot = () => this.snapshot;

  subscribe = (onChange: () => void) => {
    this.listeners.add(onChange);
    return () => { this.listeners.delete(onChange); };
  };

  nextId = () => ++this.sequence;

  change = (updater: (files: DraftFile[]) => DraftFile[]) => {
    if (this.discarded) return;
    this.notify(updater(this.snapshot));
  };

  private notify(files: DraftFile[]) {
    this.snapshot = files;
    for (const f of this.listeners) f();
  }

  discard() {
    this.discarded = true;
    this.notify([]);
  }
}

// 本地 File 不写入存储；每个已经存在的会话在当前标签页共用自己的待发文件和上传回执。
const byConversation = new Map<string, AttachmentDraft>();

export function attachmentDraft(id?: string) {
  if (id !== undefined) {
    const existing = byConversation.get(id);
    if (existing) return existing;
  }
  const draft = new AttachmentDraft();
  if (id !== undefined) bindAttachmentDraft(draft, id);
  return draft;
}

export function bindAttachmentDraft(draft: AttachmentDraft, id: string) {
  if (draft.discarded || draft.conversationId !== undefined) return;
  draft.conversationId = id;
  byConversation.set(id, draft);
}

export function discardAttachmentDraft(id: string) {
  byConversation.get(id)?.discard();
  byConversation.delete(id);
}

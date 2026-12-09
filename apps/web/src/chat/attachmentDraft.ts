import type { Attachment } from "../model/Attachment";
import { readDraft, saveDraft } from "./drafts";

export type UploadItem = {
  id: number;
  file: File;
  state: "queued" | "uploading" | "failed";
  error?: string;
  retry?: boolean;
};

class AttachmentDraft {
  private snapshot: { items: UploadItem[] } = { items: [] };
  private readonly listeners = new Set<() => void>();
  private sequence = 0;
  conversationId?: string;
  discarded = false;

  getSnapshot = () => this.snapshot;

  subscribe = (onChange: () => void) => {
    this.listeners.add(onChange);
    return () => { this.listeners.delete(onChange); };
  };

  private notify(items = this.snapshot.items) {
    this.snapshot = { items };
    for (const f of this.listeners) f();
  }

  enqueue(files: File[]) {
    const items = files.map((file): UploadItem => ({ id: ++this.sequence, file, state: "queued" }));
    this.change((list) => [...list, ...items]);
    return items;
  }

  change(updater: (items: UploadItem[]) => UploadItem[]) {
    if (!this.discarded) this.notify(updater(this.snapshot.items));
  }

  receipts() {
    return readDraft(this.conversationId).attachments;
  }

  changeReceipts(update: (files: Attachment[]) => Attachment[]) {
    if (this.discarded) return;
    saveDraft(this.conversationId, { attachments: update(this.receipts()) });
    this.notify();
  }

  complete(id: number, receipt: Attachment) {
    if (this.discarded) return;
    saveDraft(this.conversationId, { attachments: [...this.receipts(), receipt] });
    this.change((items) => items.filter((item) => item.id !== id));
  }

  discard() {
    this.discarded = true;
    this.notify([]);
  }
}

// 不把未完成的本地 File 写入存储；每个已经存在的会话在当前标签页共用自己的上传状态。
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

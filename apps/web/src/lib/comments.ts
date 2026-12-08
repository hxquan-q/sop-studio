import type { ByRequest } from "../model/ByRequest";
import type { Comment } from "../model/Comment";
import type { CommentReply } from "../model/CommentReply";
import type { NewComment } from "../model/NewComment";
import { projectPath, request } from "./api";

function post<T>(path: string, body: unknown) {
  return request<T>(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

function commentPath(projectId: string, commentId: string) {
  return `${projectPath(projectId)}/comments/${encodeURIComponent(commentId)}`;
}

export function listComments(projectId: string, pageId: string, signal?: AbortSignal) {
  return request<Comment[]>(`${projectPath(projectId)}/comments?pageId=${encodeURIComponent(pageId)}`, { signal });
}

export function addComment(projectId: string, comment: NewComment) {
  return post<Comment>(`${projectPath(projectId)}/comments`, comment);
}

export function replyComment(projectId: string, commentId: string, reply: CommentReply) {
  return post<Comment>(`${commentPath(projectId, commentId)}/replies`, reply);
}

export function settleComment(projectId: string, commentId: string, action: "resolve" | "reopen", body: ByRequest) {
  return post<Comment>(`${commentPath(projectId, commentId)}/${action}`, body);
}

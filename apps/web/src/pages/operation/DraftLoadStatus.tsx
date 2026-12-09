import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";

export function DraftLoadStatus({ error, loading, hasDrafts, retry }: {
  error: string;
  loading: boolean;
  hasDrafts: boolean;
  retry: () => void;
}) {
  if (!error) {
    if (!loading || hasDrafts) return null;
    return (
      <span role="status" className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
        <Spinner aria-hidden="true" />读取本页草稿
      </span>
    );
  }

  return (
    <div className="flex min-w-0 max-w-full flex-wrap items-center gap-2">
      {loading ? (
        <span role="status" className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
          <Spinner aria-hidden="true" />正在重试读取草稿
        </span>
      ) : (
        <span role="alert" className="min-w-0 max-w-full text-xs text-destructive wrap-anywhere">{error}</span>
      )}
      <Button type="button" size="sm" variant="outline" aria-disabled={loading}
        className="aria-disabled:opacity-50" onClick={() => { if (!loading) retry(); }}>
        重试读取草稿
      </Button>
    </div>
  );
}

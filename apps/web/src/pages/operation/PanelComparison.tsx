import { fixtureUrl } from "../../data/fixtures";
import { cn } from "@/lib/utils";

export function PanelComparison({ before, after, assetUrl = fixtureUrl, large = false }: {
  before: string; after: string; assetUrl?: (path: string) => string; large?: boolean;
}) {
  return <div className="grid min-w-0 grid-cols-2 gap-2">
    {[{ name: "原图", path: before }, { name: "草稿图", path: after }].map(({ name, path }) =>
      <figure key={name} className="grid min-w-0 gap-1">
        <figcaption className="text-xs font-medium text-muted-foreground">{name}</figcaption>
        <div className={cn("grid min-w-0 place-items-center overflow-hidden rounded-md border bg-background", large ? "h-36" : "h-24")}>
          {path ? <img src={assetUrl(path)} alt={name} loading="lazy" className="size-full min-h-0 object-contain" />
            : <span className="text-xs text-muted-foreground">无图</span>}
        </div>
      </figure>)}
  </div>;
}

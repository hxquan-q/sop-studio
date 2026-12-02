import { ChevronDown, LockKeyhole, Search, Star } from "lucide-react";
import { useRef, useState } from "react";
import { getProducts, type Product } from "./api";
import { OperationWorkspace } from "./OperationWorkspace";
import { useResource } from "./useResource";

const DEFAULT_PRODUCT = "1149";
const DEFAULT_PAGE = "A05";

interface Selection {
  productId: string;
  pageId?: string;
}

interface CatalogProps {
  products: Product[];
  product: Product;
  pageId?: string;
  onProduct: (id: string) => void;
  onPage: (id: string) => void;
}

function Catalog({ products, product, pageId, onProduct, onPage }: CatalogProps) {
  const [query, setQuery] = useState("");
  const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const matches = product.pages.filter((page) => {
    const text = `${page.id} ${page.name} ${page.stage}`.toLowerCase();
    return terms.every((term) => text.includes(term));
  });

  return (
    <>
      <div className="next-catalog-tools">
        <div className="next-models" role="group" aria-label="机型">
          {products.map((model) => (
            <button
              key={model.id}
              type="button"
              aria-pressed={model.id === product.id}
              onClick={() => {
                if (model.id === product.id) return;
                setQuery("");
                onProduct(model.id);
              }}
            >
              {model.name}
            </button>
          ))}
        </div>
        <label className="next-search">
          <Search size={16} aria-hidden="true" />
          <span className="next-visually-hidden">搜索当前机型工序</span>
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="搜索编号、名称或阶段"
          />
        </label>
      </div>
      <div className="next-catalog-count" role="status">
        {terms.length ? `${matches.length} / ${product.pages.length} 道工序` : `${product.pages.length} 道工序`}
      </div>
      <nav className="next-operation-list" aria-label={`${product.name} 工序`}>
        {matches.length ? (
          <ul>
            {matches.map((page) => (
              <li key={page.id}>
                <button
                  className="next-operation"
                  type="button"
                  aria-current={page.id === pageId ? "page" : undefined}
                  onClick={() => onPage(page.id)}
                >
                  <span className="next-operation-code">{page.id}</span>
                  <span>{page.name}</span>
                  {page.critical && (
                    <>
                      <Star className="next-critical" size={14} aria-hidden="true" />
                      <span className="next-visually-hidden">关键工序</span>
                    </>
                  )}
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="next-catalog-empty">
            {product.pages.length ? "没有匹配的工序，试试其他关键词。" : "该机型暂无工序。"}
          </p>
        )}
      </nav>
    </>
  );
}

export function Workbench() {
  const { result, retry } = useResource(getProducts);
  const [selection, setSelection] = useState<Selection>();
  const [catalogOpen, setCatalogOpen] = useState(false);
  const catalogToggle = useRef<HTMLButtonElement>(null);
  const workspace = useRef<HTMLElement>(null);

  const products = result.status === "ready" ? result.data : [];
  const product = products.find(({ id }) => id === selection?.productId)
    ?? products.find(({ id }) => id === DEFAULT_PRODUCT)
    ?? products[0];
  const preferredPage = selection?.pageId ?? (product?.id === DEFAULT_PRODUCT ? DEFAULT_PAGE : undefined);
  const page = product?.pages.find(({ id }) => id === preferredPage) ?? product?.pages[0];

  return (
    <div className="next-shell">
      <a className="next-skip" href="#sop-workspace">跳到 SOP 页面</a>
      <a className="next-skip" href="#sop-assistant">跳到工序助手</a>
      <header className="next-topbar">
        <div className="next-brand">
          <img src={`${import.meta.env.BASE_URL}favicon.svg`} width="26" height="26" alt="" />
          <span>SOP Studio</span>
        </div>
        <div className="next-release"><LockKeyhole size={15} aria-hidden="true" />正式放行不可用</div>
      </header>

      <div className="next-layout">
        <div className="next-mobile-nav">
          <button
            ref={catalogToggle}
            type="button"
            aria-expanded={catalogOpen}
            aria-controls="sop-catalog"
            onClick={() => setCatalogOpen((open) => !open)}
          >
            工序目录 <ChevronDown size={16} aria-hidden="true" />
          </button>
          <a href="#sop-assistant">工序助手</a>
        </div>
        <aside className="next-catalog" data-open={catalogOpen} id="sop-catalog" aria-labelledby="sop-catalog-heading">
          <h2 className="next-panel-heading" id="sop-catalog-heading">工序目录</h2>
          {product && (
            <Catalog
              products={products}
              product={product}
              pageId={page?.id}
              onProduct={(id) => setSelection({ productId: id })}
              onPage={(id) => {
                setSelection({ productId: product.id, pageId: id });
                setCatalogOpen(false);
                if (catalogToggle.current?.getClientRects().length) workspace.current?.focus({ preventScroll: true });
              }}
            />
          )}
          {result.status === "loading" && <p className="next-catalog-empty" role="status">正在加载机型…</p>}
          {result.status === "error" && <p className="next-catalog-empty">目录未加载</p>}
          {result.status === "ready" && !product && <p className="next-catalog-empty">暂无机型</p>}
        </aside>

        <main className="next-work-area" id="sop-workspace" ref={workspace} tabIndex={-1}>
          {product && page ? (
            <OperationWorkspace
              key={`${encodeURIComponent(product.id)}/${encodeURIComponent(page.id)}`}
              product={product}
              operation={page}
            />
          ) : (
            <>
              <section className="next-viewer" aria-label="SOP 页面">
                <div className="next-work-state">
                  {result.status === "loading" && <p role="status">正在加载工序目录…</p>}
                  {result.status === "error" && (
                    <>
                      <div role="alert"><h1>无法加载工序目录</h1><p>{result.error}</p></div>
                      <button className="next-button" type="button" onClick={retry}>重新加载目录</button>
                    </>
                  )}
                  {result.status === "ready" && (
                    <div><h1>{product ? "该机型暂无工序" : "暂无机型"}</h1><p>{product ? "可在目录中切换机型。" : "目录中没有可打开的 SOP 页面。"}</p></div>
                  )}
                </div>
              </section>
              <aside className="next-assistant" id="sop-assistant" tabIndex={-1} aria-labelledby="sop-assistant-heading">
                <h2 className="next-panel-heading" id="sop-assistant-heading">工序助手</h2>
                <p className="next-assistant-empty">打开工序后可查询原件证据或提议重排标注。</p>
              </aside>
            </>
          )}
        </main>
      </div>
    </div>
  );
}

import { useEffect, useState } from "react";
import type { CompanyLibrary } from "../model/CompanyLibrary";
import type { Page } from "../model/Page";
import type { Project } from "../model/Project";
import type { ReviewHistory } from "../model/ReviewHistory";
import type { ReviewState } from "../model/ReviewState";
import { reviewState } from "./review";

export function fixtureUrl(path: string): string {
  return `/fixtures/${path}`;
}

async function fetchJson<T>(path: string): Promise<T | null> {
  try {
    const response = await fetch(fixtureUrl(path));
    if (!response.ok) return null;
    return (await response.json()) as T;
  } catch {
    return null;
  }
}

export type Fixtures = {
  project: Project | null;
  library: CompanyLibrary | null;
  review: ReviewState | null;
  pages: Page[];
};

export async function loadFixtures(): Promise<Fixtures> {
  const [project, library, review, pageNames] = await Promise.all([
    fetchJson<Project>("project.json"),
    fetchJson<CompanyLibrary>("library.json"),
    fetchJson<ReviewHistory>("review.json"),
    fetchJson<string[]>("pages/"),
  ]);
  const pages = await Promise.all((pageNames ?? []).map((name) => fetchJson<Page>(`pages/${name}`)));
  return { project, library, review: review && reviewState(review), pages: pages.filter((page): page is Page => page !== null) };
}

export function useFixtures(): Fixtures | null {
  const [fixtures, setFixtures] = useState<Fixtures | null>(null);
  useEffect(() => {
    let active = true;
    void loadFixtures().then((loaded) => {
      if (active) setFixtures(loaded);
    });
    return () => {
      active = false;
    };
  }, []);
  return fixtures;
}

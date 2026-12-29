import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../lib/api";
import { projectsApi } from "../../lib/projects";
import { errText } from "../../lib/utils";
import { useTauriEvents } from "../../lib/useTauriEvent";
import type { WorkspaceData } from "./model";

export function useWorkspace(root: string | undefined) {
  const [snapshot, setSnapshot] = useState<{ root: string; data: WorkspaceData }>();
  const [error, setError] = useState("");
  const sequence = useRef(0);
  const active = useRef<{ root: string; queued: boolean }>();
  const refresh = useCallback(async () => {
    if (!root) return;
    if (active.current?.root === root) {
      active.current.queued = true;
      return;
    }
    const request = { root, queued: false };
    active.current = request;
    const id = ++sequence.current;
    do {
      request.queued = false;
      try {
        const [overview, projects, employees, goals] = await Promise.all([
          projectsApi.overview(), projectsApi.list(), api.listEmployees(), api.listGoals()
        ]);
        if (sequence.current !== id) return;
        setSnapshot({ root, data: { overview, projects, employees, goals } });
        setError("");
      } catch (e) {
        if (sequence.current === id) setError(errText(e));
      }
    } while (request.queued && id === sequence.current);
    if (active.current === request) active.current = undefined;
  }, [root]);
  useEffect(() => {
    setError("");
    void refresh();
    const cancel = () => { sequence.current += 1; active.current = undefined; };
    return cancel;
  }, [refresh]);
  useEffect(() => {
    if (!root) return;
    let timer: number;
    const nextDay = () => {
      const now = new Date();
      const next = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
      timer = window.setTimeout(() => { void refresh(); nextDay(); }, next.getTime() - now.getTime() + 1000);
    };
    nextDay();
    window.addEventListener("focus", refresh);
    return () => { window.removeEventListener("focus", refresh); window.clearTimeout(timer); };
  }, [root, refresh]);
  useTauriEvents(["tasks-changed", "task-updated", "projects-changed", "employees-changed", "goals-changed", "facts-changed"],
    refresh, { enabled: !!root, debounceMs: 500 });
  return { data: snapshot && snapshot.root === root ? snapshot.data : undefined, refresh, error };
}

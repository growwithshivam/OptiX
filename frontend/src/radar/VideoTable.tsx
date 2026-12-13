import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { ist } from "../api/client";
import { fmtRatio, fmtViews, type ScoredVideo } from "../api/radar";
import { Synthetic } from "../components/RadarBits";

/** Collected videos with their newest views and their score against the creator's usual. */
export function VideoTable({ videos, caption, action }: { videos: ScoredVideo[]; caption: string; action?: (v: ScoredVideo) => ReactNode }) {
  return (
    <div className="relative overflow-x-auto">
      <table className="w-full text-left text-sm">
        <caption className="sr-only">{caption}</caption>
        <thead className="text-muted">
          <tr>
            <th className="p-3 font-medium">Video</th>
            <th className="p-3 font-medium">Creator</th>
            <th className="p-3 text-right font-medium">Views</th>
            <th className="p-3 text-right font-medium">Against usual</th>
            <th className="p-3 font-medium">Published</th>
            {action && (
              <th className="p-3">
                <span className="sr-only">Actions</span>
              </th>
            )}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {videos.map((v) => (
            <tr key={v.content_item_id}>
              <td className="p-3">
                <Link to={`/radar/content/${v.content_item_id}`} className="underline">
                  {v.title ?? v.url}
                </Link>{" "}
                <Synthetic on={v.synthetic} />
              </td>
              <td className="p-3">{v.creator ?? "unknown"}</td>
              <td className="p-3 text-right tabular-nums">{fmtViews(v.views)}</td>
              <td className="p-3 text-right tabular-nums">{fmtRatio(v.ratio)}</td>
              <td className="p-3">{v.published_at ? ist(v.published_at).split(",")[0] : "unknown"}</td>
              {action && <td className="p-3 text-right">{action(v)}</td>}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

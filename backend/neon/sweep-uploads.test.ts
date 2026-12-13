import assert from "node:assert/strict";
import { test } from "node:test";
import handler, { sweep } from "./sweep-uploads.ts";

const now = Date.UTC(2026, 11, 12);
const hours = (h: number) => new Date(now - h * 3_600_000);

test("only abandoned files under incoming/ are removed, across pages", async () => {
  const calls: { name: string; input: any }[] = [];
  const pages = [
    { IsTruncated: true, NextContinuationToken: "2", Contents: [{ Key: "incoming/w/old", LastModified: hours(25) }, { Key: "incoming/w/new", LastModified: hours(1) }] },
    { IsTruncated: false, Contents: [{ Key: "incoming/w/old2", LastModified: hours(99) }, { Key: "studio/w/keep", LastModified: hours(999) }] },
  ];
  const s3 = {
    send: async (c: any) => {
      calls.push({ name: c.constructor.name, input: c.input });
      if (c.constructor.name === "ListObjectsV2Command") return pages[c.input.ContinuationToken ? 1 : 0];
      if (c.constructor.name === "ListMultipartUploadsCommand")
        return { Uploads: [{ Key: "incoming/w/part", UploadId: "a", Initiated: hours(30) }, { Key: "incoming/w/live", UploadId: "b", Initiated: hours(2) }] };
      return {};
    },
  };
  assert.deepEqual(await sweep(s3 as any, now), { deleted: 2, aborted: 1 });
  const deleted = calls.filter((c) => c.name === "DeleteObjectsCommand").flatMap((c) => c.input.Delete.Objects.map((o: any) => o.Key));
  assert.deepEqual(deleted, ["incoming/w/old", "incoming/w/old2"]);
});

test("a caller that is not Neon's trigger is refused", async () => {
  const res = await handler(new Request("https://x.test/", { method: "POST", body: "{}" }));
  assert.equal(res.status, 401);
});

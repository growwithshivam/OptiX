// Deletes uploads that were started and never finished. The browser uploads to incoming/<workspace>/<asset>;
// the media worker moves each file it accepts to studio/. Whatever is still in incoming/ a day later was
// abandoned. Neon stores bucket lifecycle rules but does not run them, so this runs on a schedule (neon.ts).
import { AbortMultipartUploadCommand, DeleteObjectsCommand, ListMultipartUploadsCommand, ListObjectsV2Command, S3Client } from "@aws-sdk/client-s3";
import { parseTriggerDelivery } from "@neon/functions/triggers";

const BUCKET = "uploads";
const PREFIX = "incoming/";
const MAX_AGE_MS = 24 * 60 * 60 * 1000;

type Sender = Pick<S3Client, "send">;

export async function sweep(s3: Sender, now: number): Promise<{ deleted: number; aborted: number }> {
  const old = (d?: Date) => !!d && now - d.getTime() > MAX_AGE_MS;
  let deleted = 0;
  let aborted = 0;
  let token: string | undefined;
  do {
    const page = await s3.send(new ListObjectsV2Command({ Bucket: BUCKET, Prefix: PREFIX, ContinuationToken: token }));
    // Checked again here: nothing outside incoming/ is ever deleted, whatever the listing returns.
    const keys = (page.Contents ?? []).filter((o) => o.Key?.startsWith(PREFIX) && old(o.LastModified)).map((o) => ({ Key: o.Key! }));
    if (keys.length) {
      const res = await s3.send(new DeleteObjectsCommand({ Bucket: BUCKET, Delete: { Objects: keys, Quiet: true } }));
      deleted += keys.length - (res.Errors?.length ?? 0);
    }
    token = page.IsTruncated ? page.NextContinuationToken : undefined;
  } while (token);
  // One page (1,000) a run is plenty: the next hour takes the rest.
  const parts = await s3.send(new ListMultipartUploadsCommand({ Bucket: BUCKET, Prefix: PREFIX }));
  for (const u of parts.Uploads ?? []) {
    if (!u.Key?.startsWith(PREFIX) || !old(u.Initiated)) continue;
    await s3.send(new AbortMultipartUploadCommand({ Bucket: BUCKET, Key: u.Key, UploadId: u.UploadId }));
    aborted++;
  }
  return { deleted, aborted };
}

// The function has a public address. Only Neon's own trigger carries the header this checks; the proxy strips it from callers.
export default async function handler(request: Request): Promise<Response> {
  const parsed = await parseTriggerDelivery(request);
  if (!parsed.ok) return new Response(parsed.error, { status: parsed.error === "invalid_body" ? 400 : 401 });
  const result = await sweep(new S3Client({ forcePathStyle: true }), Date.now());
  console.log(JSON.stringify({ event: "sweep_uploads", invocation: parsed.invocation.invocationId, ...result }));
  return Response.json(result);
}

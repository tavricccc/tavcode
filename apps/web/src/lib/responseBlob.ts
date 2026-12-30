// A proxy may omit Content-Length or send a compressed size.
export async function responseBlob(response: Response, limit: number, onProgress?: (percent: number) => void): Promise<Blob> {
  if ((!Number.isFinite(limit) && !onProgress) || !response.body) return response.blob();
  const tooLarge = new Error("檔案超過預覽上限，請下載原檔");
  if (Number(response.headers.get("content-length")) > limit) {
    await response.body.cancel();
    throw tooLarge;
  }
  const total = response.headers.get("content-encoding") ? 0 : Number(response.headers.get("content-length"));
  let bytes = 0;
  let told = 0;
  const stream = response.body.pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
    transform(chunk, controller) {
      bytes += chunk.byteLength;
      if (bytes > limit) throw tooLarge;
      const percent = total ? Math.min(100, Math.floor(bytes / total * 100)) : 0;
      if (percent > told) onProgress?.(told = percent);
      controller.enqueue(chunk);
    },
  }));
  return new Response(stream, {headers: response.headers}).blob();
}

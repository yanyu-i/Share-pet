import * as ort from "onnxruntime-web/wasm";
import wasmUrl from "onnxruntime-web/ort-wasm-simd-threaded.wasm?url";
import modelUrl from "../assets/u2netp.onnx?url";

const MODEL_SIZE = 320;
const OUTPUT_SIZE = 1024;
const INPUT_LIMIT = 20 * 1024 * 1024;
const CHANNEL_MEAN = [0.485, 0.456, 0.406];
const CHANNEL_STD = [0.229, 0.224, 0.225];

ort.env.wasm.numThreads = 1;
ort.env.wasm.wasmPaths = { wasm: new URL(wasmUrl, self.location.href).href };

let model: Promise<ort.InferenceSession> | undefined;
const worker = self as unknown as {
  onmessage: ((event: MessageEvent<{ file: File; cutout: boolean }>) => void) | null;
  postMessage: (response: { png: Blob } | { error: string }) => void;
};

worker.onmessage = async ({ data: { file, cutout } }) => {
  try {
    worker.postMessage({ png: await prepareImage(file, cutout) });
  } catch (e) {
    worker.postMessage({ error: e instanceof Error ? e.message : "无法处理这张图像" });
  }
};

async function prepareImage(file: File, removeBackground: boolean) {
  if (file.size > INPUT_LIMIT) throw new Error("请选择 20 MiB 以内的图像");
  const bitmap = await createImageBitmap(file);
  const ratio = Math.min(1, OUTPUT_SIZE / Math.max(bitmap.width, bitmap.height));
  const width = Math.max(1, Math.round(bitmap.width * ratio));
  const height = Math.max(1, Math.round(bitmap.height * ratio));
  const output = new OffscreenCanvas(width, height);
  const outContext = output.getContext("2d", { willReadFrequently: true })!;
  outContext.drawImage(bitmap, 0, 0, width, height);
  bitmap.close();

  if (!removeBackground) return output.convertToBlob({ type: "image/png" });
  const source = outContext.getImageData(0, 0, width, height);
  if (file.type === "image/png" && source.data.some((alpha, i) => i % 4 === 3 && alpha < 255)) {
    return output.convertToBlob({ type: "image/png" });
  }

  const maskCanvas = new OffscreenCanvas(MODEL_SIZE, MODEL_SIZE);
  const maskContext = maskCanvas.getContext("2d", { willReadFrequently: true })!;
  maskContext.drawImage(output, 0, 0, MODEL_SIZE, MODEL_SIZE);
  const pixels = maskContext.getImageData(0, 0, MODEL_SIZE, MODEL_SIZE).data;
  const count = MODEL_SIZE * MODEL_SIZE;
  const input = new Float32Array(count * 3);
  let peak = 1;
  for (let i = 0; i < pixels.length; i += 4) {
    peak = Math.max(peak, pixels[i], pixels[i + 1], pixels[i + 2]);
  }
  for (let channel = 0; channel < 3; channel++) {
    for (let i = 0; i < count; i++) {
      input[channel * count + i] = (pixels[i * 4 + channel] / peak - CHANNEL_MEAN[channel]) / CHANNEL_STD[channel];
    }
  }

  model ??= ort.InferenceSession.create(new URL(modelUrl, self.location.href).href, {
    executionProviders: ["wasm"],
  }).catch(error => { model = undefined; throw error; });
  const session = await model;
  const image = new ort.Tensor("float32", input, [1, 3, MODEL_SIZE, MODEL_SIZE]);
  const firstOutput = session.outputNames[0];
  const prediction = (await session.run({ [session.inputNames[0]]: image }, [firstOutput]))[firstOutput];
  if (!(prediction.data instanceof Float32Array) || prediction.data.length !== count) {
    throw new Error("抠图模型返回了未知的形状");
  }
  const mask = prediction.data;
  let low = Infinity;
  let high = -Infinity;
  for (const value of mask) {
    low = Math.min(low, value);
    high = Math.max(high, value);
  }
  if (!(high > low)) throw new Error("未辨识到要保留的主体");

  const alpha = maskContext.createImageData(MODEL_SIZE, MODEL_SIZE);
  for (let i = 0; i < count; i++) {
    alpha.data[i * 4 + 3] = Math.round(255 * (mask[i] - low) / (high - low));
  }
  maskContext.putImageData(alpha, 0, 0);
  outContext.globalCompositeOperation = "destination-in";
  outContext.drawImage(maskCanvas, 0, 0, width, height);

  const cutout = outContext.getImageData(0, 0, width, height).data;
  let left = width;
  let top = height;
  let right = -1;
  let bottom = -1;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      if (cutout[(y * width + x) * 4 + 3] < 96) continue;
      left = Math.min(left, x);
      top = Math.min(top, y);
      right = Math.max(right, x);
      bottom = Math.max(bottom, y);
    }
  }
  if (right < left) throw new Error("未辨识到要保留的主体");
  const padding = Math.ceil(Math.max(right - left, bottom - top) * 0.04);
  left = Math.max(0, left - padding);
  top = Math.max(0, top - padding);
  right = Math.min(width - 1, right + padding);
  bottom = Math.min(height - 1, bottom + padding);
  const cropped = new OffscreenCanvas(right - left + 1, bottom - top + 1);
  cropped.getContext("2d")!.drawImage(output, -left, -top);
  return cropped.convertToBlob({ type: "image/png" });
}

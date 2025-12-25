/**
 * image-join-wasm - High-performance image stitching library
 *
 * Re-exports all WASM bindings for convenient usage.
 */

// Re-export everything from the generated bindings
export {
  default,
  initSync,
  init_panic_hook,
  ImageStitcher,
  PngStreamingStitcher,
  JpegStreamingStitcher,
  TrueStreamingStitcher,
  OutputFormat,
} from './pkg/image_join_wasm.js';

// Re-export types
export type {
  InitInput,
  InitOutput,
} from './pkg/image_join_wasm.js';

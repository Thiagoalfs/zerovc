import { convertToWebP } from '../utils/image';

export interface ImageOptimizationOptions {
  maxWidth?: number;
  maxHeight?: number;
  quality?: number;
  targetMimeType?: 'image/webp' | 'image/jpeg';
}

/**
 * Compresses and converts image files to lightweight WebP format before uploading.
 * Skips animated GIFs and SVGs to preserve animation and vector fidelity.
 */
export async function optimizeImageForUpload(
  file: File,
  options: ImageOptimizationOptions = {}
): Promise<File> {
  return convertToWebP(file, {
    maxWidth: options.maxWidth ?? 1920,
    maxHeight: options.maxHeight ?? 1080,
    quality: options.quality ?? 0.85,
    targetMimeType: options.targetMimeType ?? 'image/webp',
    preserveWebP: false,
    keepSmallerOriginal: true,
  });
}

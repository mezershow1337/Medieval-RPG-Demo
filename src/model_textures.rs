//! Текстуры моделей отдельными файлами: `*.mtex.jpg` и `*.mtex.png` рядом с glb (модель
//! ссылается на них по имени, см. `tools/models/externalize_textures.py`).
//!
//! Встроенные в glb картинки загрузчик glTF распаковывает все разом, ещё до того, как их
//! увидит игра: сотня текстур 2048 у людей — это 1,7 ГБ несжатых пикселей в оперативной
//! памяти одновременно, а у двухсот пятидесяти предметов по три текстуры — больше десяти.
//! Отдельные файлы загружает этот загрузчик:
//!
//! - ключ кэша считается по самому файлу (сжатым байтам), и со второго запуска готовая BC7
//!   с мип-уровнями читается из кэша на диске — картинка вообще не распаковывается;
//! - при первом запуске распаковка, мип-уровни и сжатие идут в пуле сжатия текстур, где
//!   потоков столько же, сколько ядер, — в памяти одновременно лишь несколько несжатых
//!   картинок, сколько бы их ни грузилось;
//! - готовая текстура уходит в видеокарту без копии в оперативной памяти и порциями (см.
//!   `gpu_upload`), с учётом настройки «Текстуры» (лишние верхние мип-уровни не грузятся);
//! - крупные уровни текстур моделей подгружаются по расстоянию до камеры (`tex_stream`): сразу
//!   грузятся уровни до 512, с диска читается лишь их часть файла кэша.
//!
//! Карта нормалей — по имени файла (`…_n.mtex.*`): у неё мип-уровни с перенормировкой.

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext, RenderAssetUsages};
use bevy::image::{CompressedImageFormats, ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageType};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;

#[derive(Default, TypePath)]
pub struct ModelTextureLoader;

#[derive(Debug)]
pub struct ModelTextureError(String);

impl std::fmt::Display for ModelTextureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ModelTextureError {}

/// Карта нормалей ли это — по имени файла: `…_n.mtex.jpg`.
pub fn is_normal_map(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split(".mtex.").next().unwrap_or(name);
    stem.ends_with("_n")
}

/// Из сжатых байтов файла — готовая текстура: из кэша или распаковка, мип-уровни и BC7.
/// `ext` — "jpg" или "png".
pub fn build_texture(bytes: &[u8], ext: &str, srgb: bool, normal: bool) -> Result<Image, ModelTextureError> {
    load_texture(bytes, ext, srgb, normal, false).map(|(img, _)| img)
}

/// Как [`build_texture`], а при `stream` (текстура подгружается по расстоянию, см. `tex_stream`)
/// — только уровни не крупнее [`crate::tex_stream::START`] и сведения для подгрузки остальных из
/// кэша. Без файла в кэше (диск полон, кэш выключен) подгрузки нет: текстура целиком.
pub fn load_texture(bytes: &[u8], ext: &str, srgb: bool, normal: bool, stream: bool) -> Result<(Image, Option<crate::tex_stream::StreamInfo>), ModelTextureError> {
    let bc = crate::tex_compress::enabled();
    let q = crate::tex_compress::quality();
    let key = bc.then(|| crate::tex_compress::key(&[bytes], &format!("mtex|{ext}|{srgb}|n{normal}|q{q:?}")));
    if let Some(k) = key {
        if stream {
            if let Some(t) = crate::tex_compress::load_tail(k, crate::tex_stream::START) {
                let info = crate::tex_stream::StreamInfo::new(k, t.full_width, t.full_height);
                return Ok((t.cached.into_image(), info));
            }
        } else if let Some(c) = crate::tex_compress::load(k) {
            return Ok((c.into_image(), None));
        }
    }
    let img = Image::from_buffer(bytes, ImageType::Extension(ext), CompressedImageFormats::NONE, srgb, ImageSampler::Default, RenderAssetUsages::RENDER_WORLD).map_err(|e| ModelTextureError(format!("не читается: {e}")))?;
    let format = if srgb { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm };
    let mut img = if img.texture_descriptor.format == format { img } else { img.convert(format).ok_or_else(|| ModelTextureError(format!("формат {:?} не переводится в RGBA8", img.texture_descriptor.format)))? };
    crate::textures::generate_mips(&mut img, normal);
    let mut info = None;
    if let Some(k) = key
        && crate::tex_compress::compress(&mut img, q)
        && crate::tex_compress::store(k, &img)
        && stream
    {
        let size = img.texture_descriptor.size;
        info = crate::tex_stream::StreamInfo::new(k, size.width, size.height);
        if info.is_some() {
            crate::textures::cap_size(&mut img, crate::tex_stream::START);
        }
    }
    img.asset_usage = RenderAssetUsages::RENDER_WORLD;
    Ok((img, info))
}

impl AssetLoader for ModelTextureLoader {
    type Asset = Image;
    // Те же настройки, что у обычного загрузчика картинок: их выставляет загрузчик glTF
    // (sRGB или линейная, сэмплер).
    type Settings = ImageLoaderSettings;
    type Error = ModelTextureError;

    async fn load(&self, reader: &mut dyn Reader, settings: &ImageLoaderSettings, ctx: &mut LoadContext<'_>) -> Result<Image, ModelTextureError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await.map_err(|e| ModelTextureError(format!("не читается: {e}")))?;
        let path = ctx.path().path().to_string_lossy().replace('\\', "/");
        let ext = if path.ends_with(".png") { "png" } else { "jpg" };
        let normal = is_normal_map(&path);
        let srgb = settings.is_srgb && !normal;
        let repeat = !matches!(&settings.sampler, ImageSampler::Descriptor(d) if d.address_mode_u == ImageAddressMode::ClampToEdge);
        let stream = crate::tex_stream::enabled();
        let task = crate::tex_compress::pool().spawn(async move { load_texture(&bytes, ext, srgb, normal, stream) });
        let (mut img, info) = task.await.map_err(|e| ModelTextureError(format!("{path}: {e}")))?;
        match info {
            // Крупные уровни подгрузит tex_stream, когда модель окажется близко к камере.
            Some(info) => crate::tex_stream::register(&path, info),
            None => crate::textures::cap_size(&mut img, crate::textures::texture_cap()),
        }
        img.sampler = crate::textures::quality_sampler(repeat);
        img.asset_usage = RenderAssetUsages::RENDER_WORLD;
        Ok(img)
    }

    fn extensions(&self) -> &[&str] {
        &["mtex.jpg", "mtex.png"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_maps_are_recognised_by_name() {
        assert!(is_normal_map("models/items/tex/comfrey_1_n.mtex.jpg"));
        assert!(is_normal_map("humans_12_n.mtex.png"));
        assert!(!is_normal_map("models/items/tex/comfrey_0_c.mtex.jpg"));
        assert!(!is_normal_map("models/items/tex/canon_mr.mtex.jpg"));
    }

    /// Файл → текстура с полной цепочкой мип-уровней в RGBA8 (без сжатия: BC7 включается,
    /// только когда видеокарта его умеет).
    #[test]
    fn png_becomes_mipmapped_texture() {
        let mut png = Vec::new();
        {
            let img = bevy::image::Image::new_fill(
                bevy::render::render_resource::Extent3d { width: 64, height: 32, depth_or_array_layers: 1 },
                bevy::render::render_resource::TextureDimension::D2,
                &[200, 100, 50, 255],
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::all(),
            );
            let dynimg = img.try_into_dynamic().unwrap();
            dynimg.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        }
        let tex = build_texture(&png, "png", true, false).unwrap();
        assert_eq!(tex.texture_descriptor.size.width, 64);
        assert_eq!(tex.texture_descriptor.mip_level_count, 7);
        assert_eq!(tex.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
        assert_eq!(tex.asset_usage, RenderAssetUsages::RENDER_WORLD);
    }
}

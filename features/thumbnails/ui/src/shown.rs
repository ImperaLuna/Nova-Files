// GPUI keeps a drawn image in its atlas until drop_image, even after the last Arc goes.
// https://github.com/ImperaLuna/zed/tree/2033650502b1d0ec524b8913bf5a01b9463bed5d/crates/gpui
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::RenderImage;

#[derive(Default)]
pub struct ShownThumbnails(HashMap<usize, Arc<RenderImage>>);

impl ShownThumbnails {
    pub fn get(&self, row: usize) -> Option<&Arc<RenderImage>> {
        self.0.get(&row)
    }

    #[must_use]
    pub fn insert(&mut self, row: usize, image: Arc<RenderImage>) -> Option<Arc<RenderImage>> {
        self.0.insert(row, image)
    }

    #[must_use]
    pub fn keep_rows(&mut self, rows: &Range<usize>) -> Vec<Arc<RenderImage>> {
        self.0
            .extract_if(|row, _| !rows.contains(row))
            .map(|(_, image)| image)
            .collect()
    }

    pub fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.keys().copied()
    }

    #[must_use]
    pub fn move_rows(&mut self, to: &HashMap<usize, usize>) -> Vec<Arc<RenderImage>> {
        let mut dropped = Vec::new();
        for (row, image) in std::mem::take(&mut self.0) {
            match to.get(&row) {
                Some(&row) => drop(self.0.insert(row, image)),
                None => dropped.push(image),
            }
        }
        dropped
    }

    #[must_use]
    pub fn take_all(&mut self) -> Vec<Arc<RenderImage>> {
        self.0.drain().map(|(_, image)| image).collect()
    }
}

#[cfg(test)]
mod tests {
    use image::{Frame, RgbaImage};

    use super::*;

    fn image() -> Arc<RenderImage> {
        Arc::new(RenderImage::new([Frame::new(RgbaImage::new(1, 1))]))
    }

    fn ids(images: &[Arc<RenderImage>]) -> Vec<gpui::ImageId> {
        let mut ids: Vec<_> = images.iter().map(|image| image.id).collect();
        ids.sort_unstable_by_key(|id| id.0);
        ids
    }

    #[test]
    fn rows_out_of_range_are_handed_back() {
        let mut shown = ShownThumbnails::default();
        let images: Vec<_> = (0..5).map(|_| image()).collect();
        for (row, image) in images.iter().enumerate() {
            assert!(shown.insert(row, Arc::clone(image)).is_none());
        }

        let gone = shown.keep_rows(&(1..3));

        assert_eq!(
            ids(&gone),
            ids(&[&images[0], &images[3], &images[4]].map(Arc::clone))
        );
        assert!(shown.get(0).is_none());
        assert_eq!(shown.get(1).map(|image| image.id), Some(images[1].id));
        assert_eq!(shown.get(2).map(|image| image.id), Some(images[2].id));
        assert_eq!(ids(&shown.keep_rows(&(1..3))), []);
    }

    #[test]
    fn a_replaced_thumbnail_is_handed_back() {
        let mut shown = ShownThumbnails::default();
        let first = image();
        assert!(shown.insert(4, Arc::clone(&first)).is_none());

        let replaced = shown.insert(4, image());

        assert_eq!(replaced.map(|image| image.id), Some(first.id));
    }

    #[test]
    fn thumbnails_move_with_their_files_and_the_rest_come_back() {
        let mut shown = ShownThumbnails::default();
        let images: Vec<_> = (0..3).map(|_| image()).collect();
        for (row, image) in images.iter().enumerate() {
            assert!(shown.insert(row, Arc::clone(image)).is_none());
        }

        let dropped = shown.move_rows(&HashMap::from([(0, 1), (2, 3)]));

        assert_eq!(ids(&dropped), [images[1].id]);
        assert!(shown.get(0).is_none());
        assert_eq!(shown.get(1).map(|image| image.id), Some(images[0].id));
        assert_eq!(shown.get(3).map(|image| image.id), Some(images[2].id));
    }

    #[test]
    fn taking_all_empties_the_set() {
        let mut shown = ShownThumbnails::default();
        let images: Vec<_> = (0..3).map(|_| image()).collect();
        for (row, image) in images.iter().enumerate() {
            assert!(shown.insert(row, Arc::clone(image)).is_none());
        }

        assert_eq!(ids(&shown.take_all()), ids(&images));
        assert!(shown.get(0).is_none());
        assert_eq!(ids(&shown.take_all()), []);
    }
}

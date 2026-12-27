//! Integration tests for deterministic sprite atlas packing and layout hashing.

use std::collections::BTreeSet;

use aetheria_render::{
    AtlasItem, AtlasPackError, AtlasPage, AtlasRect, DEFAULT_ATLAS_EXTRUSION,
    DEFAULT_ATLAS_MAX_PAGE_SIZE, DEFAULT_ATLAS_PADDING, SpriteAtlasPacker,
};

fn items_fixture() -> Vec<AtlasItem> {
    vec![
        AtlasItem::new("hero", 24, 32),
        AtlasItem::new("run_a", 16, 16),
        AtlasItem::new("run_b", 16, 16),
        AtlasItem::new("wall", 40, 10),
        AtlasItem::new("icon", 8, 8),
        AtlasItem::new("tall", 5, 48),
        AtlasItem::new("skull", 12, 12),
        AtlasItem::new("torch", 10, 20),
    ]
}

fn assert_valid_layout(packer: &SpriteAtlasPacker, pages: &[AtlasPage], inputs: &[AtlasItem]) {
    let border = packer.padding + packer.extrusion;
    let mut seen_ids = BTreeSet::new();
    for page in pages {
        assert!(page.width.is_power_of_two());
        assert!(page.height.is_power_of_two());
        assert!(page.width <= packer.max_page_size);
        assert!(page.height <= packer.max_page_size);
        assert_eq!(page.layout_hash.len(), 64);
        assert!(
            page.layout_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert!(!page.rects.is_empty());
        let page_bounds = AtlasRect::new(0, 0, page.width, page.height);
        let mut total_area = 0_u64;
        let mut inflated = Vec::new();
        let mut ordered_keys = Vec::new();
        for (id, rect) in &page.rects {
            assert!(
                seen_ids.insert(id.clone()),
                "duplicate id across pages: {id}"
            );
            ordered_keys.push(id.as_str());
            let source = inputs
                .iter()
                .find(|item| item.id == *id)
                .expect("rect id must come from input");
            assert_eq!(rect.width, source.width);
            assert_eq!(rect.height, source.height);
            assert!(page_bounds.contains_rect(rect), "rect {id} outside page");
            let padded = rect.inflate(border).expect("inflate");
            assert!(
                page_bounds.contains_rect(&padded),
                "padded rect {id} outside page: {padded:?} in {page_bounds:?}"
            );
            for other in &inflated {
                assert!(
                    !padded.overlaps(other),
                    "padded rect {id} overlaps another padded rect"
                );
            }
            inflated.push(padded);
            total_area += rect.area();
        }
        let mut expected_keys: Vec<&str> = page.rects.keys().map(String::as_str).collect();
        expected_keys.sort_unstable();
        assert_eq!(ordered_keys, expected_keys);
        assert_eq!(page.used_area, total_area);
    }
    assert_eq!(seen_ids.len(), inputs.len());
}

#[test]
fn single_item_has_exact_content_rect_and_power_of_two_page() {
    let packer = SpriteAtlasPacker::new(0, 0, 256);
    let items = vec![AtlasItem::new("hero", 16, 9)];
    let pages = packer.pack(&items).expect("pack");
    assert_eq!(pages.len(), 1);
    let page = &pages[0];
    assert_eq!(page.width, 16);
    assert_eq!(page.height, 16);
    assert_eq!(page.rects.len(), 1);
    assert_eq!(page.rect("hero"), Some(&AtlasRect::new(0, 0, 16, 9)));
    assert_eq!(page.rect("missing"), None);
    assert_eq!(page.used_area, 16 * 9);
    assert_eq!(page.layout_hash.len(), 64);
    assert_valid_layout(&packer, &pages, &items);
    assert_eq!(packer.pack(&items).expect("repeat"), pages);

    let padded_packer = SpriteAtlasPacker::new(2, 1, 256);
    let padded_items = vec![AtlasItem::new("gem", 10, 5)];
    let padded_pages = padded_packer.pack(&padded_items).expect("padded pack");
    assert_eq!(padded_pages.len(), 1);
    let padded_page = &padded_pages[0];
    assert_eq!(padded_page.width, 16);
    assert_eq!(padded_page.height, 16);
    let rect = *padded_page.rect("gem").expect("gem rect");
    assert_eq!(rect, AtlasRect::new(3, 3, 10, 5));
    assert_eq!(rect.inflate(3), Some(AtlasRect::new(0, 0, 16, 11)));
    assert_eq!(padded_page.used_area, 50);
    assert_valid_layout(&padded_packer, &padded_pages, &padded_items);
}

#[test]
fn multiple_items_pack_without_overlap_and_are_order_independent() {
    let packer = SpriteAtlasPacker::new(1, 2, 128);
    let items = items_fixture();
    let pages = packer.pack(&items).expect("pack");
    assert!(!pages.is_empty());
    assert_valid_layout(&packer, &pages, &items);
    assert_eq!(packer.pack(&items).expect("repeat"), pages);

    let mut reversed = items.clone();
    reversed.reverse();
    let mut rotated = items.clone();
    rotated.rotate_left(3);
    let reversed_pages = packer.pack(&reversed).expect("reversed");
    let rotated_pages = packer.pack(&rotated).expect("rotated");
    assert_eq!(pages, reversed_pages);
    assert_eq!(pages, rotated_pages);
    let hashes: Vec<&str> = pages.iter().map(|page| page.layout_hash.as_str()).collect();
    let reversed_hashes: Vec<&str> = reversed_pages
        .iter()
        .map(|page| page.layout_hash.as_str())
        .collect();
    assert_eq!(hashes, reversed_hashes);

    // Equal-sized ties sort by ascending id and place deterministically left-to-right.
    let tie_packer = SpriteAtlasPacker::new(0, 0, 32);
    let tie_items = vec![AtlasItem::new("b", 8, 8), AtlasItem::new("a", 8, 8)];
    let tie_pages = tie_packer.pack(&tie_items).expect("ties");
    assert_eq!(tie_pages.len(), 1);
    assert_eq!(tie_pages[0].width, 16);
    assert_eq!(tie_pages[0].rect("a"), Some(&AtlasRect::new(0, 0, 8, 8)));
    assert_eq!(tie_pages[0].rect("b"), Some(&AtlasRect::new(8, 0, 8, 8)));
    let mut tie_reversed = tie_items.clone();
    tie_reversed.reverse();
    assert_eq!(tie_pages, tie_packer.pack(&tie_reversed).expect("ties rev"));
}

#[test]
fn hashes_change_with_config_id_and_layout() {
    let item = vec![AtlasItem::new("hero", 16, 9)];
    let base = SpriteAtlasPacker::new(0, 0, 256).pack(&item).expect("base");
    let other_max = SpriteAtlasPacker::new(0, 0, 512).pack(&item).expect("max");
    assert_eq!(base[0].width, other_max[0].width);
    assert_eq!(base[0].rects, other_max[0].rects);
    assert_ne!(base[0].layout_hash, other_max[0].layout_hash);

    let padded = SpriteAtlasPacker::new(1, 0, 256)
        .pack(&item)
        .expect("padded");
    assert_ne!(base[0].layout_hash, padded[0].layout_hash);

    let renamed = vec![AtlasItem::new("villain", 16, 9)];
    let renamed_pages = SpriteAtlasPacker::new(0, 0, 256)
        .pack(&renamed)
        .expect("renamed");
    assert_ne!(base[0].layout_hash, renamed_pages[0].layout_hash);

    let resized = vec![AtlasItem::new("hero", 16, 8)];
    let resized_pages = SpriteAtlasPacker::new(0, 0, 256)
        .pack(&resized)
        .expect("resized");
    assert_eq!(base[0].width, resized_pages[0].width);
    assert_ne!(base[0].layout_hash, resized_pages[0].layout_hash);
}

#[test]
fn multi_page_packing_keeps_power_of_two_bounds() {
    // Four 16x16 items fit exactly into a 32x32 page; the fifth starts a second page.
    let packer = SpriteAtlasPacker::new(0, 0, 32);
    let items: Vec<AtlasItem> = (0..5)
        .map(|i| AtlasItem::new(format!("tile_{i}"), 16, 16))
        .collect();
    let pages = packer.pack(&items).expect("multi page");
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].width, 32);
    assert_eq!(pages[0].height, 32);
    assert_eq!(pages[0].rects.len(), 4);
    assert_eq!(pages[1].width, 16);
    assert_eq!(pages[1].height, 16);
    assert_eq!(pages[1].rects.len(), 1);
    assert_ne!(pages[0].layout_hash, pages[1].layout_hash);
    assert_valid_layout(&packer, &pages, &items);

    // Items that cannot share a max-sized page each get their own deterministic page.
    let large_packer = SpriteAtlasPacker::new(0, 0, 64);
    let large_items: Vec<AtlasItem> = (0..4)
        .map(|i| AtlasItem::new(format!("big_{i}"), 40, 40))
        .collect();
    let large_pages = large_packer.pack(&large_items).expect("large pages");
    assert_eq!(large_pages.len(), 4);
    for page in &large_pages {
        assert_eq!(page.width, 64);
        assert_eq!(page.height, 64);
        assert_eq!(page.rects.len(), 1);
    }
    assert_valid_layout(&large_packer, &large_pages, &large_items);
    let mut reversed = large_items.clone();
    reversed.reverse();
    assert_eq!(
        large_pages,
        large_packer.pack(&reversed).expect("large rev")
    );
}

#[test]
fn invalid_inputs_and_config_are_rejected() {
    let packer = SpriteAtlasPacker::new(1, 2, 64);
    assert!(packer.validate().is_ok());
    assert_eq!(packer.border().expect("border"), 3);
    assert_eq!(packer.pack(&[]).expect("empty"), Vec::<AtlasPage>::new());

    let default = SpriteAtlasPacker::default();
    assert_eq!(default.padding, DEFAULT_ATLAS_PADDING);
    assert_eq!(default.extrusion, DEFAULT_ATLAS_EXTRUSION);
    assert_eq!(default.max_page_size, DEFAULT_ATLAS_MAX_PAGE_SIZE);
    assert!(default.validate().is_ok());

    for bad in [
        SpriteAtlasPacker::new(0, 0, 0),
        SpriteAtlasPacker::new(0, 0, 100),
        SpriteAtlasPacker::new(32, 32, 64),
        SpriteAtlasPacker::new(u32::MAX, 1, 1024),
    ] {
        assert!(matches!(
            bad.validate(),
            Err(AtlasPackError::InvalidConfig(_))
        ));
        assert!(matches!(
            bad.pack(&[AtlasItem::new("a", 1, 1)]),
            Err(AtlasPackError::InvalidConfig(_))
        ));
    }

    for item in [
        AtlasItem::new("zero_w", 0, 10),
        AtlasItem::new("zero_h", 10, 0),
    ] {
        let id = item.id.clone();
        assert_eq!(packer.pack(&[item]), Err(AtlasPackError::ZeroDimension(id)));
    }

    let duplicate = vec![AtlasItem::new("dup", 4, 4), AtlasItem::new("dup", 8, 8)];
    assert_eq!(
        packer.pack(&duplicate),
        Err(AtlasPackError::DuplicateId("dup".to_string()))
    );

    for item in [
        AtlasItem::new("big", 65, 10),
        AtlasItem::new("big", 10, 65),
        AtlasItem::new("big", 59, 10),
    ] {
        match packer.pack(&[item]) {
            Err(AtlasPackError::ItemTooLarge {
                id, max_page_size, ..
            }) => {
                assert_eq!(id, "big");
                assert_eq!(max_page_size, 64);
            }
            other => panic!("expected ItemTooLarge, got {other:?}"),
        }
    }
}

#[test]
fn rect_helpers_check_bounds_and_overlap() {
    let rect = AtlasRect::new(2, 3, 10, 4);
    assert_eq!(rect.right(), 12);
    assert_eq!(rect.bottom(), 7);
    assert_eq!(rect.area(), 40);
    assert!(!rect.is_empty());
    assert!(AtlasRect::new(0, 0, 0, 5).is_empty());
    assert!(AtlasRect::new(0, 0, 5, 0).is_empty());
    assert!(!rect.overlaps(&AtlasRect::new(12, 3, 4, 4)));
    assert!(!rect.overlaps(&AtlasRect::new(2, 7, 4, 4)));
    assert!(rect.overlaps(&AtlasRect::new(11, 6, 4, 4)));
    assert!(!rect.overlaps(&AtlasRect::new(2, 3, 0, 4)));
    assert!(rect.contains_rect(&AtlasRect::new(2, 3, 10, 4)));
    assert!(rect.contains_rect(&AtlasRect::new(4, 4, 5, 2)));
    assert!(!rect.contains_rect(&AtlasRect::new(4, 4, 9, 2)));
    assert_eq!(rect.inflate(2), Some(AtlasRect::new(0, 1, 14, 8)));
    assert_eq!(rect.inflate(3), None);
    assert_eq!(AtlasRect::new(0, 0, u32::MAX, 1).inflate(1), None);
}

#[test]
fn atlas_types_expose_serde_and_schema_contracts() {
    fn assert_contract<T: serde::Serialize + serde::de::DeserializeOwned + schemars::JsonSchema>() {
    }
    assert_contract::<AtlasRect>();
    assert_contract::<AtlasItem>();
    assert_contract::<AtlasPage>();
    assert_contract::<SpriteAtlasPacker>();
    let page_schema = format!("{:?}", schemars::schema_for!(AtlasPage));
    assert!(page_schema.contains("rects") || page_schema.contains("AtlasPage"));
    let packer_schema = format!("{:?}", schemars::schema_for!(SpriteAtlasPacker));
    assert!(packer_schema.contains("max_page_size"));
}

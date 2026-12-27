use aetheria_ecs::EntityId;
use aetheria_math::Vec2;
use aetheria_sim::{
    ChunkCoord, ChunkGridBounds, ChunkStreamer, MAX_LOADED_CHUNKS, MAX_STREAM_RADIUS_CHUNKS,
    SceneChunk, StreamingError, WorldStreamingRegion,
};

fn base_region() -> WorldStreamingRegion {
    WorldStreamingRegion::new(10.0, Vec2::new(0.0, 0.0), 1, 2, 64).expect("valid region")
}

fn entity(index: u32, generation: u32) -> EntityId {
    EntityId::new(index, generation)
}

#[test]
fn region_validation_coordinates_bounds_and_distances() {
    assert_eq!(
        WorldStreamingRegion::new(0.0, Vec2::ZERO, 1, 2, 8).unwrap_err(),
        StreamingError::InvalidChunkSize
    );
    assert_eq!(
        WorldStreamingRegion::new(-10.0, Vec2::ZERO, 1, 2, 8).unwrap_err(),
        StreamingError::InvalidChunkSize
    );
    assert_eq!(
        WorldStreamingRegion::new(f32::NAN, Vec2::ZERO, 1, 2, 8).unwrap_err(),
        StreamingError::InvalidChunkSize
    );
    assert_eq!(
        WorldStreamingRegion::new(10.0, Vec2::new(f32::INFINITY, 0.0), 1, 2, 8).unwrap_err(),
        StreamingError::InvalidOrigin
    );
    assert_eq!(
        WorldStreamingRegion::new(10.0, Vec2::ZERO, 2, 2, 8).unwrap_err(),
        StreamingError::InvalidRadii {
            load_radius: 2,
            unload_radius: 2
        }
    );
    assert_eq!(
        WorldStreamingRegion::new(10.0, Vec2::ZERO, 2, 1, 8).unwrap_err(),
        StreamingError::InvalidRadii {
            load_radius: 2,
            unload_radius: 1
        }
    );
    assert_eq!(
        WorldStreamingRegion::new(10.0, Vec2::ZERO, 1, MAX_STREAM_RADIUS_CHUNKS + 1, 8)
            .unwrap_err(),
        StreamingError::RadiusTooLarge {
            load_radius: 1,
            unload_radius: MAX_STREAM_RADIUS_CHUNKS + 1
        }
    );
    assert_eq!(
        WorldStreamingRegion::new(10.0, Vec2::ZERO, 1, 2, 0).unwrap_err(),
        StreamingError::InvalidMaxLoadedChunks
    );
    assert_eq!(
        WorldStreamingRegion::new(10.0, Vec2::ZERO, 1, 2, MAX_LOADED_CHUNKS + 1).unwrap_err(),
        StreamingError::InvalidMaxLoadedChunks
    );
    assert_eq!(
        ChunkGridBounds::new(ChunkCoord::new(1, 0), ChunkCoord::new(0, 0)).unwrap_err(),
        StreamingError::InvalidGridBounds
    );
    assert_eq!(
        ChunkGridBounds::new(ChunkCoord::new(0, 1), ChunkCoord::new(0, 0)).unwrap_err(),
        StreamingError::InvalidGridBounds
    );

    let region = WorldStreamingRegion::new(10.0, Vec2::new(-5.0, 3.0), 2, 3, 16)
        .unwrap()
        .with_grid_bounds(ChunkCoord::new(-2, -1), ChunkCoord::new(2, 1))
        .unwrap();
    assert_eq!(region.chunk_size(), 10.0);
    assert_eq!(region.origin(), Vec2::new(-5.0, 3.0));
    assert_eq!(region.load_radius(), 2);
    assert_eq!(region.unload_radius(), 3);
    assert_eq!(region.max_loaded_chunks(), 16);
    assert!(region.grid_bounds().is_some());
    assert!(region.in_bounds(ChunkCoord::new(-2, -1)));
    assert!(region.in_bounds(ChunkCoord::new(2, 1)));
    assert!(!region.in_bounds(ChunkCoord::new(-3, 0)));
    assert!(!region.in_bounds(ChunkCoord::new(0, 2)));
    assert!(base_region().in_bounds(ChunkCoord::new(-9_000, 12_345)));

    let chunk_size = 10.0;
    let origin = Vec2::new(-5.0, 3.0);
    let flat = WorldStreamingRegion::new(chunk_size, origin, 1, 2, 8).unwrap();
    assert_eq!(
        flat.chunk_coord_for_position(Vec2::new(-5.0, 3.0)).unwrap(),
        ChunkCoord::new(0, 0)
    );
    assert_eq!(
        flat.chunk_coord_for_position(Vec2::new(4.999, 12.999))
            .unwrap(),
        ChunkCoord::new(0, 0)
    );
    assert_eq!(
        flat.chunk_coord_for_position(Vec2::new(5.0, 13.0)).unwrap(),
        ChunkCoord::new(1, 1)
    );
    assert_eq!(
        flat.chunk_coord_for_position(Vec2::new(-5.001, 2.999))
            .unwrap(),
        ChunkCoord::new(-1, -1)
    );
    assert_eq!(
        flat.chunk_coord_for_position(Vec2::new(f32::NAN, 0.0))
            .unwrap_err(),
        StreamingError::NonFinitePosition
    );
    assert_eq!(
        flat.chunk_coord_for_position(Vec2::new(0.0, f32::INFINITY))
            .unwrap_err(),
        StreamingError::NonFinitePosition
    );
    assert_eq!(
        flat.chunk_coord_for_position(Vec2::new(f32::MAX, 0.0))
            .unwrap_err(),
        StreamingError::CoordinateOverflow
    );

    let bounds = flat.chunk_bounds(ChunkCoord::new(-1, 0));
    assert_eq!(bounds.min, Vec2::new(-15.0, 3.0));
    assert_eq!(bounds.max, Vec2::new(-5.0, 13.0));
    assert!(bounds.contains(Vec2::new(-15.0, 3.0)));
    assert!(bounds.contains(Vec2::new(-5.001, 12.999)));
    assert!(!bounds.contains(Vec2::new(-5.0, 3.0)));
    assert!(!bounds.contains(Vec2::new(-15.0, 13.0)));

    assert_eq!(
        ChunkCoord::new(0, 0).chebyshev_distance(ChunkCoord::new(3, -4)),
        4
    );
    assert_eq!(
        ChunkCoord::new(i32::MIN, 0).chebyshev_distance(ChunkCoord::new(i32::MAX, 0)),
        4_294_967_295
    );
}

#[test]
fn scene_chunk_maintains_sorted_entities() {
    let region = base_region();
    let coord = ChunkCoord::new(0, 0);
    let mut chunk = SceneChunk::new(coord, region.chunk_bounds(coord), 7);
    assert_eq!(chunk.coord, coord);
    assert_eq!(chunk.generation, 7);
    assert!(chunk.entities.is_empty());

    assert!(chunk.insert_entity(entity(4, 1)));
    assert!(chunk.insert_entity(entity(1, 1)));
    assert!(chunk.insert_entity(entity(2, 1)));
    assert!(!chunk.insert_entity(entity(4, 1)));
    assert_eq!(
        chunk.entities,
        vec![entity(1, 1), entity(2, 1), entity(4, 1)]
    );
    assert!(chunk.contains_entity(entity(2, 1)));
    assert!(chunk.remove_entity(entity(2, 1)));
    assert!(!chunk.remove_entity(entity(2, 1)));
    assert_eq!(chunk.entities, vec![entity(1, 1), entity(4, 1)]);
}

#[test]
fn initial_stream_loads_canonical_square_and_is_idempotent() {
    let region = base_region();
    let mut streamer = ChunkStreamer::new(region.clone());
    assert_eq!(streamer.center(), region.origin());
    assert_eq!(streamer.active_count(), 0);
    assert_eq!(streamer.loaded_coords(), Vec::<ChunkCoord>::new());

    let step = streamer.stream_around(Vec2::new(5.0, 5.0)).expect("stream");
    assert_eq!(step.center_coord, ChunkCoord::new(0, 0));
    assert!(step.unloaded.is_empty());
    assert_eq!(step.retained_count, 0);
    assert_eq!(step.active_count, 9);

    let expected: Vec<ChunkCoord> = (-1..=1)
        .flat_map(|x| (-1..=1).map(move |y| ChunkCoord::new(x, y)))
        .collect();
    assert_eq!(step.loaded, expected);
    assert_eq!(streamer.loaded_coords(), expected);
    assert_eq!(streamer.active_count(), 9);
    assert_eq!(streamer.center(), Vec2::new(5.0, 5.0));

    let loaded_chunks: Vec<SceneChunk> = streamer.loaded_chunks().cloned().collect();
    assert_eq!(loaded_chunks.len(), 9);
    for (chunk, coord) in loaded_chunks.iter().zip(expected.iter()) {
        assert_eq!(chunk.coord, *coord);
        assert_eq!(chunk.bounds, region.chunk_bounds(*coord));
        assert!(chunk.entities.is_empty());
        assert!(streamer.is_loaded(*coord));
        assert_eq!(streamer.chunk(*coord), Some(chunk));
    }
    assert_eq!(streamer.chunk(ChunkCoord::new(0, 0)).unwrap().generation, 1);
    assert_eq!(
        streamer.chunk(ChunkCoord::new(-1, -1)).unwrap().generation,
        2
    );
    assert_eq!(streamer.chunk(ChunkCoord::new(1, 1)).unwrap().generation, 9);
    assert_eq!(streamer.chunk(ChunkCoord::new(2, 0)), None);
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(0, 0)),
        Some(&[][..])
    );

    let stats = streamer.stats();
    assert_eq!(stats.stream_requests, 1);
    assert_eq!(stats.loads, 9);
    assert_eq!(stats.unloads, 0);
    assert_eq!(stats.peak_active_chunks, 9);

    let repeat = streamer.stream_around(Vec2::new(5.0, 5.0)).expect("repeat");
    assert!(repeat.loaded.is_empty());
    assert!(repeat.unloaded.is_empty());
    assert_eq!(repeat.retained_count, 9);
    assert_eq!(repeat.active_count, 9);
    let stats = streamer.stats();
    assert_eq!(stats.stream_requests, 2);
    assert_eq!(stats.loads, 9);
    assert_eq!(stats.unloads, 0);
    assert_eq!(stats.retained_total, 9);
}

#[test]
fn unload_hysteresis_avoids_boundary_thrashing() {
    let mut streamer = ChunkStreamer::new(base_region());
    let initial = streamer
        .stream_around(Vec2::new(5.0, 5.0))
        .expect("initial");
    assert_eq!(initial.active_count, 9);

    // Center moves one chunk east: old chunks are at Chebyshev distance <= 2,
    // exactly the unload radius, so none unload.
    let shift = streamer.stream_around(Vec2::new(15.0, 5.0)).expect("shift");
    assert_eq!(shift.center_coord, ChunkCoord::new(1, 0));
    assert!(shift.unloaded.is_empty());
    assert_eq!(
        shift.loaded,
        vec![
            ChunkCoord::new(2, -1),
            ChunkCoord::new(2, 0),
            ChunkCoord::new(2, 1)
        ]
    );
    assert_eq!(shift.retained_count, 9);
    assert_eq!(shift.active_count, 12);
    assert!(streamer.is_loaded(ChunkCoord::new(-1, -1)));

    // Returning to the original chunk keeps the newly loaded column through
    // the same hysteresis band and requests nothing new.
    let back = streamer.stream_around(Vec2::new(5.0, 5.0)).expect("back");
    assert!(back.loaded.is_empty());
    assert!(back.unloaded.is_empty());
    assert_eq!(back.retained_count, 12);
    assert_eq!(back.active_count, 12);
    assert!(streamer.is_loaded(ChunkCoord::new(2, 1)));

    // Jumping far away unloads every previous chunk and loads the new 3x3 ring.
    let far = streamer
        .stream_around(Vec2::new(105.0, 105.0))
        .expect("far");
    assert_eq!(far.center_coord, ChunkCoord::new(10, 10));
    assert_eq!(far.unloaded.len(), 12);
    let mut sorted_unloaded = far.unloaded.clone();
    sorted_unloaded.sort_unstable();
    assert_eq!(far.unloaded, sorted_unloaded);
    assert_eq!(far.retained_count, 0);
    assert_eq!(far.active_count, 9);
    assert_eq!(far.loaded.len(), 9);
    assert!(!streamer.is_loaded(ChunkCoord::new(2, 1)));
    assert!(streamer.is_loaded(ChunkCoord::new(10, 10)));
    assert!(streamer.is_loaded(ChunkCoord::new(9, 9)));
    assert!(streamer.is_loaded(ChunkCoord::new(11, 11)));

    let stats = streamer.stats();
    assert_eq!(stats.stream_requests, 4);
    assert_eq!(stats.loads, 12 + 9);
    assert_eq!(stats.unloads, 12);
}

#[test]
fn bounded_world_filters_loaded_chunks() {
    let region = base_region()
        .with_grid_bounds(ChunkCoord::new(-1, -1), ChunkCoord::new(0, 0))
        .unwrap();
    let mut streamer = ChunkStreamer::new(region);
    let step = streamer
        .stream_around(Vec2::new(5.0, 5.0))
        .expect("bounded initial");
    assert_eq!(
        step.loaded,
        vec![
            ChunkCoord::new(-1, -1),
            ChunkCoord::new(-1, 0),
            ChunkCoord::new(0, -1),
            ChunkCoord::new(0, 0),
        ]
    );
    assert_eq!(step.active_count, 4);

    let outside = streamer
        .stream_around(Vec2::new(105.0, 105.0))
        .expect("outside grid");
    assert_eq!(outside.center_coord, ChunkCoord::new(10, 10));
    assert!(outside.loaded.is_empty());
    assert_eq!(outside.unloaded.len(), 4);
    assert_eq!(outside.active_count, 0);
    assert_eq!(streamer.active_count(), 0);
}

#[test]
fn max_loaded_cap_uses_distance_then_coordinate_priority() {
    let region = WorldStreamingRegion::new(10.0, Vec2::ZERO, 2, 3, 5).expect("capped region");
    let mut streamer = ChunkStreamer::new(region);

    let first = streamer.stream_around(Vec2::new(0.0, 0.0)).expect("first");
    assert_eq!(
        first.loaded,
        vec![
            ChunkCoord::new(-1, -1),
            ChunkCoord::new(-1, 0),
            ChunkCoord::new(-1, 1),
            ChunkCoord::new(0, -1),
            ChunkCoord::new(0, 0),
        ]
    );
    assert_eq!(first.active_count, 5);
    assert_eq!(streamer.active_count(), 5);

    // A small center shift inside the unload radius cannot load more because
    // the cap is already full; existing residents are not evicted.
    let shifted = streamer
        .stream_around(Vec2::new(15.0, 5.0))
        .expect("shifted");
    assert!(shifted.loaded.is_empty());
    assert!(shifted.unloaded.is_empty());
    assert_eq!(shifted.retained_count, 5);
    assert_eq!(shifted.active_count, 5);

    let repeat = streamer
        .stream_around(Vec2::new(15.0, 5.0))
        .expect("repeat");
    assert!(repeat.loaded.is_empty());
    assert!(repeat.unloaded.is_empty());

    // Jumping far unloads all old chunks first, then reloads the nearest five
    // around the new center with the same deterministic tie-break.
    let far = streamer
        .stream_around(Vec2::new(100.0, 100.0))
        .expect("far");
    assert_eq!(far.unloaded.len(), 5);
    assert_eq!(
        far.loaded,
        vec![
            ChunkCoord::new(9, 9),
            ChunkCoord::new(9, 10),
            ChunkCoord::new(9, 11),
            ChunkCoord::new(10, 9),
            ChunkCoord::new(10, 10),
        ]
    );
    assert_eq!(far.active_count, 5);
    let stats = streamer.stats();
    assert_eq!(stats.loads, 10);
    assert_eq!(stats.unloads, 5);
    assert_eq!(stats.peak_active_chunks, 5);
}

#[test]
fn entity_ownership_moves_persists_across_unload_and_reload() {
    let mut streamer = ChunkStreamer::new(base_region());
    streamer.stream_around(Vec2::new(5.0, 5.0)).expect("stream");

    let e1 = entity(1, 1);
    let e2 = entity(2, 1);
    let e3 = entity(3, 1);
    let e4 = entity(4, 1);
    assert_eq!(
        streamer.register_entity(e1, Vec2::new(5.0, 5.0)),
        Ok(ChunkCoord::new(0, 0))
    );
    assert_eq!(
        streamer.register_entity(e2, Vec2::new(1.0, 1.0)),
        Ok(ChunkCoord::new(0, 0))
    );
    assert_eq!(
        streamer.register_entity(e3, Vec2::new(15.0, 5.0)),
        Ok(ChunkCoord::new(1, 0))
    );
    assert_eq!(
        streamer.register_entity(e4, Vec2::new(-5.0, -5.0)),
        Ok(ChunkCoord::new(-1, -1))
    );
    assert_eq!(
        streamer.register_entity(e1, Vec2::new(5.0, 5.0)),
        Err(StreamingError::EntityAlreadyTracked(e1))
    );
    assert_eq!(
        streamer.register_entity(EntityId::INVALID, Vec2::ZERO),
        Err(StreamingError::InvalidEntity)
    );
    assert_eq!(
        streamer.register_entity(entity(9, 1), Vec2::new(f32::NAN, 0.0)),
        Err(StreamingError::NonFinitePosition)
    );
    assert_eq!(
        streamer.remove_entity(entity(9, 1)),
        Err(StreamingError::EntityNotTracked(entity(9, 1)))
    );
    assert_eq!(
        streamer.update_entity_position(entity(9, 1), Vec2::ZERO),
        Err(StreamingError::EntityNotTracked(entity(9, 1)))
    );

    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(0, 0)),
        Some(&[e1, e2][..])
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(1, 0)),
        Some(&[e3][..])
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(-1, -1)),
        Some(&[e4][..])
    );
    assert_eq!(streamer.entities_in_chunk(ChunkCoord::new(5, 5)), None);
    assert_eq!(streamer.entity_chunk(e1), Some(ChunkCoord::new(0, 0)));

    // Move e1 across chunks via track_entity, then within the same chunk.
    assert_eq!(
        streamer.track_entity(e1, Vec2::new(15.0, 5.0)),
        Ok(Some(ChunkCoord::new(0, 0)))
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(0, 0)),
        Some(&[e2][..])
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(1, 0)),
        Some(&[e1, e3][..])
    );
    assert_eq!(streamer.stats().entity_moves, 1);
    assert_eq!(streamer.track_entity(e1, Vec2::new(18.0, 8.0)), Ok(None));
    assert_eq!(
        streamer.update_entity_position(e1, Vec2::new(18.0, 8.0)),
        Ok(ChunkCoord::new(1, 0))
    );
    assert_eq!(streamer.stats().entity_moves, 1);
    assert_eq!(
        streamer.update_entity_position(e1, Vec2::new(-5.0, -5.0)),
        Ok(ChunkCoord::new(-1, -1))
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(1, 0)),
        Some(&[e3][..])
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(-1, -1)),
        Some(&[e1, e4][..])
    );
    assert_eq!(streamer.stats().entity_moves, 2);

    // New entity in an unloaded chunk is still owned for future loads.
    let e6 = entity(6, 2);
    assert_eq!(streamer.track_entity(e6, Vec2::new(55.0, 55.0)), Ok(None));
    assert_eq!(streamer.entity_chunk(e6), Some(ChunkCoord::new(5, 5)));
    assert!(!streamer.is_loaded(ChunkCoord::new(5, 5)));

    // Unload every chunk, keep ownership records intact.
    let away = streamer
        .stream_around(Vec2::new(505.0, 505.0))
        .expect("away");
    assert_eq!(away.unloaded.len(), 9);
    assert!(streamer.is_loaded(ChunkCoord::new(50, 50)));
    assert_eq!(streamer.entities_in_chunk(ChunkCoord::new(5, 5)), None);
    assert_eq!(streamer.entity_chunk(e1), Some(ChunkCoord::new(-1, -1)));
    assert_eq!(streamer.entity_chunk(e3), Some(ChunkCoord::new(1, 0)));
    assert_eq!(streamer.entity_chunk(e6), Some(ChunkCoord::new(5, 5)));

    // Streaming onto the previously unloaded chunk materializes its entity.
    streamer
        .stream_around(Vec2::new(55.0, 55.0))
        .expect("e6 chunk");
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(5, 5)),
        Some(&[e6][..])
    );
    assert!(!streamer.is_loaded(ChunkCoord::new(0, 0)));

    // Return: entity lists are restored from ownership in sorted order.
    streamer.stream_around(Vec2::new(5.0, 5.0)).expect("return");
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(-1, -1)),
        Some(&[e1, e4][..])
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(0, 0)),
        Some(&[e2][..])
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(1, 0)),
        Some(&[e3][..])
    );
    assert!(
        streamer
            .loaded_chunks()
            .all(|chunk| chunk.entities.windows(2).all(|pair| pair[0] < pair[1]))
    );

    // Removing while unloaded must not resurrect the entity on reload.
    streamer
        .stream_around(Vec2::new(505.0, 505.0))
        .expect("away again");
    assert_eq!(streamer.remove_entity(e3), Ok(ChunkCoord::new(1, 0)));
    assert_eq!(streamer.entity_chunk(e3), None);
    assert_eq!(streamer.stats().entity_removals, 1);
    streamer
        .stream_around(Vec2::new(5.0, 5.0))
        .expect("return again");
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(1, 0)),
        Some(&[][..])
    );
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(-1, -1)),
        Some(&[e1, e4][..])
    );

    // Removing a resident entity cleans its loaded chunk immediately.
    assert_eq!(streamer.remove_entity(e2), Ok(ChunkCoord::new(0, 0)));
    assert_eq!(
        streamer.entities_in_chunk(ChunkCoord::new(0, 0)),
        Some(&[][..])
    );
    assert_eq!(
        streamer.remove_entity(e2),
        Err(StreamingError::EntityNotTracked(e2))
    );
    let stats = streamer.stats();
    assert_eq!(stats.entity_registrations, 5);
    assert_eq!(stats.entity_moves, 2);
    assert_eq!(stats.entity_removals, 2);
}

#[test]
fn serde_schema_and_repeatability_are_deterministic() {
    let region = base_region();
    let mut a = ChunkStreamer::new(region.clone());
    let mut b = ChunkStreamer::new(region);
    for entity_index in 0..6 {
        let id = entity(entity_index, 1);
        let pos = Vec2::new(entity_index as f32 * 7.0 - 12.0, entity_index as f32 * 3.0);
        assert_eq!(a.track_entity(id, pos), b.track_entity(id, pos));
    }
    let centers = [
        Vec2::new(5.0, 5.0),
        Vec2::new(18.0, 4.0),
        Vec2::new(-42.0, 77.0),
        Vec2::new(5.0, 5.0),
    ];
    for center in centers {
        let step_a = a.stream_around(center).expect("stream a");
        let step_b = b.stream_around(center).expect("stream b");
        assert_eq!(step_a, step_b);
        assert_eq!(a.loaded_coords(), b.loaded_coords());
        assert_eq!(a.stats(), b.stats());
        let json = serde_json::to_string(&step_a).expect("serialize step");
        assert_eq!(
            json,
            serde_json::to_string(&step_b).expect("serialize step b")
        );
        let round_trip: aetheria_sim::StreamingStep =
            serde_json::from_str(&json).expect("deserialize step");
        assert_eq!(round_trip, step_a);
    }
    assert_eq!(
        a.loaded_chunks().collect::<Vec<_>>(),
        b.loaded_chunks().collect::<Vec<_>>()
    );
    let chunks: Vec<SceneChunk> = a.loaded_chunks().cloned().collect();
    let encoded = serde_json::to_string(&chunks).expect("serialize chunks");
    let decoded: Vec<SceneChunk> = serde_json::from_str(&encoded).expect("deserialize chunks");
    assert_eq!(decoded, chunks);

    let _schema = schemars::schema_for!(ChunkGridBounds);
    let _step_schema = schemars::schema_for!(aetheria_sim::StreamingStep);
    let _chunk_schema = schemars::schema_for!(SceneChunk);
    let _region_schema = schemars::schema_for!(WorldStreamingRegion);
}

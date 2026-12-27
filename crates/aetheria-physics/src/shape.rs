//! Collider geometry primitives, compound parts, and shape validation.

use aetheria_math::{Vec2, canonicalize_f32};
use serde::{Deserialize, Serialize};

use crate::types::PhysicsError;

/// Maximum number of child parts accepted in a [`ColliderShape::Compound`].
pub const MAX_COMPOUND_PARTS: usize = 32;

/// Primitive child geometry usable inside a [`ColliderShape::Compound`].
///
/// Nested compounds are intentionally disallowed so validation and query
/// conversion remain non-recursive and bounded.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CompoundPrimitive {
    /// Circle centered at the part's local pose.
    Circle {
        /// Radius in world units (must be finite and `> 0.0`).
        radius: f32,
    },
    /// Axis-aligned rectangle in the part's local frame.
    Cuboid {
        /// Half-width along local `+X` (must be finite and `> 0.0`).
        half_width: f32,
        /// Half-height along local `+Y` (must be finite and `> 0.0`).
        half_height: f32,
    },
}

impl CompoundPrimitive {
    /// Creates a circle primitive.
    #[inline]
    pub const fn circle(radius: f32) -> Self {
        Self::Circle { radius }
    }

    /// Creates a cuboid primitive from half-extents.
    #[inline]
    pub const fn cuboid(half_width: f32, half_height: f32) -> Self {
        Self::Cuboid {
            half_width,
            half_height,
        }
    }

    /// Validates finite dimensions and strictly positive extents.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        match *self {
            Self::Circle { radius } => {
                if !radius.is_finite() {
                    return Err(PhysicsError::NonFiniteInput {
                        context: "collider.compound.radius",
                    });
                }
                if radius <= 0.0 {
                    return Err(PhysicsError::InvalidDimension {
                        context: "collider.compound.radius",
                    });
                }
            }
            Self::Cuboid {
                half_width,
                half_height,
            } => {
                if !half_width.is_finite() || !half_height.is_finite() {
                    return Err(PhysicsError::NonFiniteInput {
                        context: "collider.compound.half_extents",
                    });
                }
                if half_width <= 0.0 || half_height <= 0.0 {
                    return Err(PhysicsError::InvalidDimension {
                        context: "collider.compound.half_extents",
                    });
                }
            }
        }
        Ok(())
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    #[inline]
    pub fn canonicalized(self) -> Self {
        match self {
            Self::Circle { radius } => Self::Circle {
                radius: canonicalize_f32(radius),
            },
            Self::Cuboid {
                half_width,
                half_height,
            } => Self::Cuboid {
                half_width: canonicalize_f32(half_width),
                half_height: canonicalize_f32(half_height),
            },
        }
    }
}

/// One local child shape of a [`ColliderShape::Compound`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompoundPart {
    /// Local offset relative to the compound collider origin.
    pub offset: Vec2,
    /// Optional local clockwise rotation in radians (defaults to `0.0`).
    pub rotation: f32,
    /// Primitive child geometry.
    pub shape: CompoundPrimitive,
}

impl CompoundPart {
    /// Creates a part with `shape` at `offset` and zero local rotation.
    #[inline]
    pub const fn new(shape: CompoundPrimitive, offset: Vec2) -> Self {
        Self {
            offset,
            rotation: 0.0,
            shape,
        }
    }

    /// Creates a circular part at `offset`.
    #[inline]
    pub const fn circle(radius: f32, offset: Vec2) -> Self {
        Self::new(CompoundPrimitive::circle(radius), offset)
    }

    /// Creates a cuboid part at `offset`.
    #[inline]
    pub const fn cuboid(half_width: f32, half_height: f32, offset: Vec2) -> Self {
        Self::new(CompoundPrimitive::cuboid(half_width, half_height), offset)
    }

    /// Sets the part's local clockwise rotation in radians.
    #[inline]
    pub const fn with_rotation(mut self, rotation: f32) -> Self {
        self.rotation = rotation;
        self
    }

    /// Validates the local pose and child geometry.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        if !self.offset.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "collider.compound.offset",
            });
        }
        if !self.rotation.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "collider.compound.rotation",
            });
        }
        self.shape.validate()
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    #[inline]
    pub fn canonicalized(&self) -> Self {
        Self {
            offset: self.offset.canonicalized(),
            rotation: canonicalize_f32(self.rotation),
            shape: self.shape.canonicalized(),
        }
    }
}

/// 2D collider primitive shape in Y-down world units (`1 tile = 16.0` units).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ColliderShape {
    /// Circle centered at the collider pose with the given radius.
    Circle {
        /// Radius in world units (must be finite and `> 0.0`).
        radius: f32,
    },
    /// Axis-aligned rectangle (before body rotation) given by half-extents.
    Cuboid {
        /// Half-width along `+X` in world units (must be finite and `> 0.0`).
        half_width: f32,
        /// Half-height along `+Y` in world units (must be finite and `> 0.0`).
        half_height: f32,
    },
    /// Deterministic union of local primitive parts (at most [`MAX_COMPOUND_PARTS`]).
    Compound {
        /// Non-empty ordered list of child parts.
        parts: Vec<CompoundPart>,
    },
}

impl ColliderShape {
    /// Creates a compound shape from an ordered list of child parts.
    #[inline]
    pub fn compound(parts: Vec<CompoundPart>) -> Self {
        Self::Compound { parts }
    }

    /// Validates that all shape dimensions, part counts, and local poses are valid.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        match self {
            Self::Circle { radius } => {
                if !radius.is_finite() {
                    return Err(PhysicsError::NonFiniteInput {
                        context: "collider.radius",
                    });
                }
                if *radius <= 0.0 {
                    return Err(PhysicsError::InvalidDimension {
                        context: "collider.radius",
                    });
                }
            }
            Self::Cuboid {
                half_width,
                half_height,
            } => {
                if !half_width.is_finite() || !half_height.is_finite() {
                    return Err(PhysicsError::NonFiniteInput {
                        context: "collider.half_extents",
                    });
                }
                if *half_width <= 0.0 || *half_height <= 0.0 {
                    return Err(PhysicsError::InvalidDimension {
                        context: "collider.half_extents",
                    });
                }
            }
            Self::Compound { parts } => {
                if parts.is_empty() || parts.len() > MAX_COMPOUND_PARTS {
                    return Err(PhysicsError::InvalidDimension {
                        context: "collider.compound_parts",
                    });
                }
                for part in parts {
                    part.validate()?;
                }
            }
        }
        Ok(())
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    #[inline]
    pub fn canonicalized(&self) -> Self {
        match self {
            Self::Circle { radius } => Self::Circle {
                radius: canonicalize_f32(*radius),
            },
            Self::Cuboid {
                half_width,
                half_height,
            } => Self::Cuboid {
                half_width: canonicalize_f32(*half_width),
                half_height: canonicalize_f32(*half_height),
            },
            Self::Compound { parts } => Self::Compound {
                parts: parts.iter().map(CompoundPart::canonicalized).collect(),
            },
        }
    }
}

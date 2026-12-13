use super::*;

/// Whether the feet slot supports walking on powder snow.
pub(crate) fn can_walk_on_powder_snow(armor: &[Option<ItemStack>; 4]) -> bool {
    armor[3]
        .as_ref()
        .is_some_and(horizon_client::powder_snow::can_walk_on_powder_snow)
}

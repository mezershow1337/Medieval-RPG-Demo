//! Факелы в руках жителей (ночные стражники, обход, прохожие): модель факела и огонь
//! (`torch::spawn_hand_torch`) — дочерние сущности предмета в руке: когда житель убирает
//! факел, они исчезают вместе с ним. Далёкий свет гасит `torch::budget_torch_lights`.

use crate::life_client::{LifeSystems, Prop, PropSlot, ShownProp};
use bevy::prelude::*;

pub struct NightLightsPlugin;

impl Plugin for NightLightsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, torch_lights.after(LifeSystems));
    }
}

fn torch_lights(mut commands: Commands, models: Option<Res<crate::icons::ItemModels>>, slots: Query<(Entity, &ShownProp), (With<PropSlot>, Changed<ShownProp>)>) {
    let Some(models) = models else { return };
    for (e, shown) in &slots {
        if shown.0 != Some(Prop::Torch) {
            continue;
        }
        // Факел не даёт тени от своего же огня (голова у самого света).
        commands.entity(e).insert(crate::self_body::Shade::NoShadow);
        crate::torch::spawn_hand_torch(&mut commands, e, &models, (e.to_bits() % 99_991) as u32);
    }
}

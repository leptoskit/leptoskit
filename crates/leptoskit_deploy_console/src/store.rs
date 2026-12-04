use leptoskit_reactive::ArcRwSignal;
use leptoskit_reactive::Update;
use leptoskit_reactive::With;

use crate::model::Model;

thread_local! {
	static MODEL: ArcRwSignal<Model> = ArcRwSignal::new(Model::default());
}

pub fn read<T>(f: impl FnOnce(&Model) -> T) -> T {
	MODEL.with(|model| model.with(f))
}

pub fn update(f: impl FnOnce(&mut Model)) {
	MODEL.with(|model| model.update(f));
}

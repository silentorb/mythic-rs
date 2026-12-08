//! Character tags: names an accessory grants its holder while held. A character's tags
//! are **derived** from its held accessories and **counted**: every held instance adds 1 to
//! each of its tags, so a tag granted by several stacked accessories stays until the last
//! of them is removed (Marloth Unreal's `FStackableTagContainer`, fed by `UAddTags`).
//! Accessories control a tag's lifetime; there is no other way to set one.
//! See docs/features/statuses.md.

/// Index into `Definitions.tags` (interned at load from accessory definitions).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TagId(pub u16);

impl TagId {
	pub fn index(self) -> usize {
		usize::from(self.0)
	}
}

pub fn tag_id(tags: &[String], name: &str) -> Option<TagId> {
	tags.iter().position(|t| t == name).map(|i| TagId(i as u16))
}

/// Most tags one condition (or `cooldown_paused_by`) may list.
pub const MAX_LISTED_TAGS: usize = 8;

/// A short inline list of tags, so conditions stay `Copy`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TagList {
	tags: [TagId; MAX_LISTED_TAGS],
	len: u8,
}

impl TagList {
	/// `None` when empty or longer than `MAX_LISTED_TAGS`.
	pub fn from_slice(list: &[TagId]) -> Option<Self> {
		if list.is_empty() || list.len() > MAX_LISTED_TAGS {
			return None;
		}
		let mut tags = [TagId(0); MAX_LISTED_TAGS];
		tags[..list.len()].copy_from_slice(list);
		Some(Self {
			tags,
			len: list.len() as u8,
		})
	}

	pub fn as_slice(&self) -> &[TagId] {
		&self.tags[..usize::from(self.len)]
	}
}

/// A character's derived tag counts (index = `TagId`); a tag is present while its count
/// is above 0.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagCounts(Vec<u16>);

impl TagCounts {
	/// Count every tag of every held accessory instance (`granted` lists each held
	/// instance's tags).
	pub fn derive<'a>(granted: impl IntoIterator<Item = &'a [TagId]>) -> Self {
		let mut counts: Vec<u16> = Vec::new();
		for tags in granted {
			for tag in tags {
				if counts.len() <= tag.index() {
					counts.resize(tag.index() + 1, 0);
				}
				counts[tag.index()] = counts[tag.index()].saturating_add(1);
			}
		}
		TagCounts(counts)
	}

	pub fn count(&self, tag: TagId) -> u16 {
		self.0.get(tag.index()).copied().unwrap_or(0)
	}

	pub fn has(&self, tag: TagId) -> bool {
		self.count(tag) > 0
	}

	/// The present tags, in id order.
	pub fn present(&self) -> impl Iterator<Item = TagId> + '_ {
		self.0
			.iter()
			.enumerate()
			.filter(|(_, &c)| c > 0)
			.map(|(i, _)| TagId(i as u16))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn stacked_grants_keep_a_tag_until_the_last_goes() {
		let (a, b) = (TagId(0), TagId(2));
		let both: &[TagId] = &[a, b];
		let only_a: &[TagId] = &[a];
		let counts = TagCounts::derive([both, only_a]);
		assert_eq!((counts.count(a), counts.count(b), counts.count(TagId(1))), (2, 1, 0));
		assert_eq!(counts.present().collect::<Vec<_>>(), vec![a, b]);
		// One granting accessory removed: `a` stays, `b` goes.
		let counts = TagCounts::derive([only_a]);
		assert!(counts.has(a) && !counts.has(b));
		assert!(!TagCounts::default().has(a));
	}

	#[test]
	fn tag_lists_are_bounded() {
		assert!(TagList::from_slice(&[]).is_none());
		assert!(TagList::from_slice(&[TagId(0); MAX_LISTED_TAGS + 1]).is_none());
		assert_eq!(TagList::from_slice(&[TagId(3)]).unwrap().as_slice(), &[TagId(3)]);
	}
}

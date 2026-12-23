//! The line between the program and the storyteller. The program does whatever it understands and can do. It never
//! answers with nothing but a refusal while there is somebody to ask: a leaf can be picked in a forest that lists no
//! leaves, and even "no" is better said by whoever sees the whole scene.

use zi_core::magic;
use zi_core::parse::Fast;
use zi_core::*;

/// Why the program could only say no to this. `None` when it can do it, or when the world's own author wrote the
/// answer.
pub(super) fn hitch(w: &World, f: &Fast) -> Option<String> {
    let pc = w.pc();
    let written = w.realm().is_some();
    match f {
        Fast::NoWay { dir } => {
            let r = w.here()?;
            // In a written world a wall may have its own words, and some places do something to whoever tries to leave.
            let leaving = |x: &realm::Rule| x.on.starts_with("leave") && w.applies(x);
            let told =
                w.realm().is_some_and(|x| r.walls.contains_key(dir) || x.puzzle == r.id || x.rules.iter().any(leaving));
            (!told).then(|| format!("there is no way {dir} from here"))
        }
        Fast::Go { exit } => {
            let x = w.here()?.exits.get(*exit)?;
            let told = written && !x.refusal.is_empty();
            // With the right key in the hand it is simply opened.
            let key = |b: &Barrier| {
                let key = b.key.to_lowercase();
                let fits = |i: &&Item| [i.name.to_lowercase(), i.plot.to_lowercase()].contains(&key);
                !key.is_empty() && w.carried(PC).iter().any(fits)
            };
            let unlocks = !written && x.barrier.as_ref().is_some_and(|b| !b.open && key(b));
            w.blocked(pc, x).filter(|_| !told && !unlocks)
        }
        Fast::Travel(to) => {
            let known = w.path(pc, &w.here_id(), to, true).is_some_and(|p| !p.is_empty());
            (!known).then(|| "the player knows no open way there".into())
        }
        // Nothing is on record about how it looks; somebody can say.
        Fast::ExamineItem(i) => {
            let i = w.items.get(i)?;
            let bare =
                i.desc.is_empty() && i.read.is_empty() && w.held_by(&Holder::Item(i.id.clone())).next().is_none();
            bare.then(|| {
                format!("nothing is on record about how the {} looks. Describe it in a sentence or two", i.name)
            })
        }
        Fast::Take(i) => w.cant_take(pc, w.items.get(i)?),
        Fast::TakeMany(v) if v.is_empty() => Some("nothing loose is on record here".into()),
        Fast::TakeMany(v) => {
            let why: Vec<String> = v.iter().map_while(|i| w.cant_take(pc, w.items.get(i)?)).collect();
            (why.len() == v.len()).then(|| why.join(" "))
        }
        Fast::DropMany(v) if v.is_empty() => Some("the player holds nothing like that".into()),
        Fast::PutMany(v, _) if v.is_empty() => Some("the player holds nothing to put there".into()),
        Fast::Put(i, c) if w.inside(c, i) => Some("a thing can't go inside itself".into()),
        Fast::Open(i) => w.items.get(i)?.open.then(|| "it is already open".into()),
        Fast::Light(i) => w.cant_light(w.items.get(i)?),
        Fast::Douse(i) => (!w.items.get(i)?.light).then(|| "it isn't lit".into()),
        Fast::Wear(i) => {
            let slot = &w.items.get(i)?.slot;
            let on = w.carried(PC).into_iter().find(|o| o.worn && o.slot == *slot)?;
            Some(format!("they are already wearing the {} there", on.name))
        }
        Fast::Cast(n, _) => magic::cant_cast(pc, pc.spells.get(*n)?),
        _ => None,
    }
}

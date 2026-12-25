//! [Claude] 1.0.28: undo and redo of every kind of file work, in a real (unseen) Hanap with
//! throwaway files.

use super::rename_probe::Sim;
use super::*;

fn wait(s: &mut Sim) {
    for _ in 0..500 {
        s.step(vec![]);
        if s.app.file_jobs.is_empty() {
            s.step(vec![]);
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the file job did not end");
}

fn undo(s: &mut Sim) {
    s.app.perform_undo();
    wait(s);
}

fn redo(s: &mut Sim) {
    s.app.perform_redo();
    wait(s);
}

#[test]
fn everything_can_be_undone_and_redone() {
    let mut s = Sim::new("undo");
    let folder = s.app.search_tabs[0].current_folder().unwrap().to_string();
    let at = |rel: &str| format!(r"{folder}\{rel}");
    let there = |rel: &str| Path::new(&at(rel)).exists();
    std::fs::create_dir(at("sub")).unwrap();

    // Copy
    s.app.start_transfer(vec![at("alpha_file.txt")], at("sub"), false);
    wait(&mut s);
    assert!(there(r"sub\alpha_file.txt"));
    undo(&mut s);
    assert!(!there(r"sub\alpha_file.txt") && there("alpha_file.txt"), "{}", s.app.status_line);
    redo(&mut s);
    assert!(there(r"sub\alpha_file.txt"), "{}", s.app.status_line);
    undo(&mut s);

    // Pasted next to itself: the copy is selected.
    s.app.start_transfer(vec![at("alpha_file.txt")], folder.clone(), false);
    wait(&mut s);
    assert!(there("alpha_file - Copy.txt"));
    assert_eq!(s.app.selected_paths_ordered(), vec![at("alpha_file - Copy.txt")]);
    undo(&mut s);

    // Move
    s.app.start_transfer(vec![at("alpha_file.txt")], at("sub"), true);
    wait(&mut s);
    assert!(!there("alpha_file.txt"));
    undo(&mut s);
    assert!(there("alpha_file.txt") && !there(r"sub\alpha_file.txt"));
    redo(&mut s);
    assert!(!there("alpha_file.txt") && there(r"sub\alpha_file.txt"));
    undo(&mut s);

    // Recycle Bin, twice around: the second time it has another place in the bin.
    s.app.trash_paths(&[at("alpha_file.txt"), at("beta_video.mp4")]);
    wait(&mut s);
    assert!(!there("alpha_file.txt") && !there("beta_video.mp4"));
    for _ in 0..2 {
        undo(&mut s);
        assert!(there("alpha_file.txt") && there("beta_video.mp4"), "{}", s.app.status_line);
        redo(&mut s);
        assert!(!there("alpha_file.txt") && !there("beta_video.mp4"));
    }
    undo(&mut s);

    // Rename
    s.app.commit_inline_rename(&at("alpha_file.txt"), "gamma.txt", JobKind::New);
    assert!(there("gamma.txt"));
    undo(&mut s);
    assert!(there("alpha_file.txt") && !there("gamma.txt"));
    redo(&mut s);
    assert!(there("gamma.txt"));
    undo(&mut s);

    // New folder
    s.app.create_folder_in_active_dir();
    s.app.inline_rename = None;
    assert!(there("New folder"));
    undo(&mut s);
    assert!(!there("New folder"));
    redo(&mut s);
    assert!(there("New folder"));
    undo(&mut s);

    // Gone for good: nothing to undo, and an older undo is still there.
    let before = s.app.undo_stack.len();
    s.app.start_file_job(FileJob::Delete(vec![at("beta_video.mp4")]), JobKind::New);
    wait(&mut s);
    assert!(!there("beta_video.mp4"));
    assert_eq!(s.app.undo_stack.len(), before);
    file_engine::tests::clear_bin("hanap_rprobe_undo_");
}

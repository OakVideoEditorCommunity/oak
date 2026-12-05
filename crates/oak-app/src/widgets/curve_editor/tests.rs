use super::*;
use gpui_kit::{Modifiers, TestAppContext, VisualTestContext};

fn demo_points() -> Vec<CurvePoint> {
	vec![
		CurvePoint::with_handles(0.0, 0.0, CurveVec2::new(0.0, 0.5)),
		CurvePoint::with_handles(1.0, 1.0, CurveVec2::new(0.0, -0.5)),
	]
}

#[gpui_kit::test]
async fn dragging_a_point_emits_point_moved(cx: &mut TestAppContext) {
	struct Host {
		editor: Entity<CurveEditor>,
		events: Vec<CurveEditorEvent>,
	}
	impl Render for Host {
		fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
			div().size_full().child(self.editor.clone())
		}
	}

	cx.update(|cx| cx.init_colors());
	let window = cx.open_window(size(px(400.0), px(200.0)), |window, cx| {
		let editor = cx.new(|cx| CurveEditor::new(1, demo_points(), window, cx));
		let host = Host {
			editor,
			events: Vec::new(),
		};
		cx.subscribe(
			&host.editor,
			|host: &mut Host,
			 _e: Entity<CurveEditor>,
			 event: &CurveEditorEvent,
			 _cx: &mut Context<Host>| {
				host.events.push(event.clone());
			},
		)
		.detach();
		host
	});
	cx.run_until_parked();
	let host = window.root(cx).unwrap();

	let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
	// The curve editor spans the full window width, 120px tall. The
	// first point is at normalized (0,0) -> bottom-left of the canvas.
	let start = point(px(5.0), px(115.0));
	let drag_to = point(px(5.0), px(60.0));
	cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
	cx.simulate_mouse_move(
		point(px(5.0), px(105.0)),
		MouseButton::Left,
		Modifiers::none(),
	);
	cx.simulate_mouse_move(drag_to, MouseButton::Left, Modifiers::none());
	cx.simulate_mouse_up(drag_to, MouseButton::Left, Modifiers::none());
	cx.run_until_parked();

	let (points, moved) = cx.read(|app| {
		let host = host.read(app);
		let points = host.editor.read(app).points().to_vec();
		let moved = host
			.events
			.iter()
			.any(|e| matches!(e, CurveEditorEvent::PointMoved { index: 0, .. }));
		(points, moved)
	});
	assert!(moved, "expected a PointMoved event for point 0");
	assert!(
		points[0].y > 0.1,
		"point should have moved up: {:?}",
		points[0]
	);
}

#[gpui_kit::test]
async fn double_click_adds_point(cx: &mut TestAppContext) {
	struct Host {
		editor: Entity<CurveEditor>,
		events: Vec<CurveEditorEvent>,
	}
	impl Render for Host {
		fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
			div().size_full().child(self.editor.clone())
		}
	}

	cx.update(|cx| cx.init_colors());
	let window = cx.open_window(size(px(400.0), px(200.0)), |window, cx| {
		let editor = cx.new(|cx| CurveEditor::new(1, demo_points(), window, cx));
		let host = Host {
			editor,
			events: Vec::new(),
		};
		cx.subscribe(
			&host.editor,
			|host: &mut Host,
			 _e: Entity<CurveEditor>,
			 event: &CurveEditorEvent,
			 _cx: &mut Context<Host>| {
				host.events.push(event.clone());
			},
		)
		.detach();
		host
	});
	cx.run_until_parked();
	let host = window.root(cx).unwrap();

	let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
	// Double-click in the middle of the canvas (x=200, y=100).
	let pos = point(px(200.0), px(100.0));
	let modifiers = Modifiers::none();
	cx.simulate_event(MouseDownEvent {
		position: pos,
		modifiers,
		button: MouseButton::Left,
		click_count: 2,
		first_mouse: false,
	});
	cx.simulate_event(gpui_kit::MouseUpEvent {
		position: pos,
		modifiers,
		button: MouseButton::Left,
		click_count: 2,
	});
	cx.run_until_parked();

	let (count, added) = cx.read(|app| {
		let host = host.read(app);
		(
			host.editor.read(app).points().len(),
			host.events
				.iter()
				.any(|e| matches!(e, CurveEditorEvent::PointAdded { .. })),
		)
	});
	assert_eq!(count, 3);
	assert!(added);
}

#[gpui_kit::test]
async fn dragging_emits_drag_started_and_finished_and_clears_is_dragging(cx: &mut TestAppContext) {
	struct Host {
		editor: Entity<CurveEditor>,
		events: Vec<CurveEditorEvent>,
	}
	impl Render for Host {
		fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
			div().size_full().child(self.editor.clone())
		}
	}

	cx.update(|cx| cx.init_colors());
	let window = cx.open_window(size(px(400.0), px(200.0)), |window, cx| {
		let editor = cx.new(|cx| CurveEditor::new(7, demo_points(), window, cx));
		let host = Host {
			editor,
			events: Vec::new(),
		};
		cx.subscribe(
			&host.editor,
			|host: &mut Host,
			 _e: Entity<CurveEditor>,
			 event: &CurveEditorEvent,
			 _cx: &mut Context<Host>| {
				host.events.push(event.clone());
			},
		)
		.detach();
		host
	});
	cx.run_until_parked();
	let host = window.root(cx).unwrap();
	let visual = VisualTestContext::from_window(window.into(), cx).into_mut();

	let start = point(px(5.0), px(115.0));
	let mid = point(px(5.0), px(90.0));
	let end = point(px(5.0), px(65.0));
	visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
	visual.simulate_mouse_move(mid, MouseButton::Left, Modifiers::none());
	visual.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
	cx.run_until_parked();
	assert!(
		visual.read(|app| host.read(app).editor.read(app).is_dragging()),
		"editor should report is_dragging while pointer is down and dragging"
	);

	visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
	cx.run_until_parked();
	let (dragging_after, started, finished) = visual.read(|app| {
		let host = host.read(app);
		(
			host.editor.read(app).is_dragging(),
			host.events
				.iter()
				.any(|e| matches!(e, CurveEditorEvent::DragStarted { control: 7 })),
			host.events
				.iter()
				.any(|e| matches!(e, CurveEditorEvent::DragFinished { control: 7 })),
		)
	});
	assert!(!dragging_after, "mouse up clears is_dragging");
	assert!(started, "DragStarted emitted");
	assert!(finished, "DragFinished emitted");
}

#[gpui_kit::test]
async fn single_click_does_not_leave_is_dragging_stuck(cx: &mut TestAppContext) {
	cx.update(|cx| cx.init_colors());
	let window = cx.open_window(size(px(400.0), px(200.0)), |window, cx| {
		CurveEditor::new(3, demo_points(), window, cx)
	});
	cx.run_until_parked();
	let editor = window.root(cx).unwrap();
	let visual = VisualTestContext::from_window(window.into(), cx).into_mut();

	let pt = point(px(200.0), px(60.0));
	visual.simulate_mouse_down(pt, MouseButton::Left, Modifiers::none());
	visual.simulate_mouse_up(pt, MouseButton::Left, Modifiers::none());
	cx.run_until_parked();

	assert!(
		!visual.read(|app| editor.read(app).is_dragging()),
		"plain click must not leave is_dragging true"
	);
}

#[gpui_kit::test]
async fn escape_cancels_drag_without_emitting_drag_finished_or_inverting_handles(
	cx: &mut TestAppContext,
) {
	struct Host {
		editor: Entity<CurveEditor>,
		events: Vec<CurveEditorEvent>,
	}
	impl Render for Host {
		fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
			div().size_full().child(self.editor.clone())
		}
	}

	cx.update(|cx| cx.init_colors());
	let window = cx.open_window(size(px(400.0), px(200.0)), |window, cx| {
		let editor = cx.new(|cx| CurveEditor::new(9, demo_points(), window, cx));
		let host = Host {
			editor,
			events: Vec::new(),
		};
		cx.subscribe(
			&host.editor,
			|host: &mut Host,
			 _e: Entity<CurveEditor>,
			 event: &CurveEditorEvent,
			 _cx: &mut Context<Host>| {
				host.events.push(event.clone());
			},
		)
		.detach();
		host
	});
	cx.run_until_parked();
	let host = window.root(cx).unwrap();
	let visual = VisualTestContext::from_window(window.into(), cx).into_mut();

	// Focus the editor and verify Escape cancels an active point drag cleanly.
	visual.update(|window, cx| {
		let fh = host.read(cx).editor.read(cx).focus_handle(cx);
		window.focus(&fh, cx);
	});
	cx.run_until_parked();

	let start = point(px(5.0), px(115.0));
	visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
	visual.simulate_mouse_move(
		point(px(5.0), px(80.0)),
		MouseButton::Left,
		Modifiers::none(),
	);
	visual.simulate_mouse_move(
		point(px(5.0), px(65.0)),
		MouseButton::Left,
		Modifiers::none(),
	);
	cx.run_until_parked();
	visual.read(|app| {
		let host = host.read(app);
		assert!(host.editor.read(app).is_dragging());
		assert!(
			host.events
				.iter()
				.any(|event| matches!(event, CurveEditorEvent::PointMoved { .. }))
		);
	});

	visual.simulate_keystrokes("escape");
	cx.run_until_parked();
	let (dragging_after, y_restored, finished_count) = visual.read(|app| {
		let h = host.read(app);
		(
			h.editor.read(app).is_dragging(),
			h.editor.read(app).points()[0].y,
			h.events
				.iter()
				.filter(|e| matches!(e, CurveEditorEvent::DragFinished { .. }))
				.count(),
		)
	});
	assert!(!dragging_after, "escape must clear is_dragging");
	assert!(
		y_restored.abs() < 1e-6,
		"escape must restore pre-drag point position, got {y_restored}"
	);
	assert_eq!(
		finished_count, 0,
		"escape cancel must not emit DragFinished"
	);

	let event_count = visual.read(|app| host.read(app).events.len());
	let end = point(px(5.0), px(40.0));
	visual.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
	visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
	cx.run_until_parked();
	visual.read(|app| {
		let host = host.read(app);
		assert_eq!(host.editor.read(app).points(), demo_points().as_slice());
		assert_eq!(
			host.events.len(),
			event_count,
			"cancelled drag emitted an edit"
		);
		assert!(!host.editor.read(app).is_dragging());
	});

	// Directly verify handle clamping prevents inverted Bezier handle X offsets.
	visual.update(|_window, cx| {
		let ed = host.read(cx).editor.clone();
		ed.update(cx, |ed, cx| {
			ed.move_handle(0, HandleSide::Out, CurveVec2::new(-0.4, 0.5), cx);
			ed.move_handle(1, HandleSide::In, CurveVec2::new(1.4, 0.5), cx);
		});
	});
	let (out_x, in_x) = visual.read(|app| {
		let pts = host.read(app).editor.read(app).points().to_vec();
		(pts[0].handle_out.unwrap().x, pts[1].handle_in.unwrap().x)
	});
	assert!(
		out_x >= 0.0,
		"HandleSide::Out must stay non-negative, got {out_x}"
	);
	assert!(
		in_x <= 0.0,
		"HandleSide::In must stay non-positive, got {in_x}"
	);
}

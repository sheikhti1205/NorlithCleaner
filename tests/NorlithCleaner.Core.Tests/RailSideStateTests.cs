using NorlithCleaner.Core.Monitoring;
using Xunit;

namespace NorlithCleaner.Core.Tests;

public sealed class RailSideStateTests
{
    [Fact]
    public void The_rail_starts_visible_unless_something_in_front_hides_it()
    {
        var state = new RailSideState();

        state.Start(0, obscured: false, docked: false);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
        Assert.Equal(RailPanel.None, state.Panel);
        Assert.False(state.IsSuppressed);
    }

    [Fact]
    public void A_rail_started_behind_a_program_is_obscured_until_it_resumes()
    {
        var state = new RailSideState();

        state.Start(0, obscured: true, docked: false);

        Assert.Equal(RailVisibility.Obscured, state.Visibility);

        state.Resume(10);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
    }

    [Fact]
    public void Hide_shows_the_handle_even_with_auto_hide_off()
    {
        var state = new RailSideState { AutoHideEnabled = false };
        state.Start(0, obscured: false, docked: false);

        Assert.True(state.Hide(5));

        Assert.Equal(RailVisibility.Handle, state.Visibility);
        Assert.Equal(RailPanel.None, state.Panel);
    }

    [Fact]
    public void A_resting_pointer_reveals_the_rail_at_the_delay_and_not_a_millisecond_before()
    {
        var state = new RailSideState { RevealDelayMs = 3_000 };
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);

        state.EnterHandle(1_000);

        Assert.Equal(4_000, state.RevealDeadline);

        state.Advance(3_999);

        Assert.Equal(RailVisibility.Handle, state.Visibility);

        state.Advance(4_000);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
        Assert.True(state.WantsSample);
    }

    [Fact]
    public void A_click_on_the_handle_reveals_at_once()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);

        state.Press(10, fromHandle: true);

        Assert.True(state.ReleasePress(20, onHandle: true));
        Assert.Equal(RailVisibility.Visible, state.Visibility);
    }

    [Fact]
    public void A_press_that_ends_off_the_handle_does_not_reveal()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);

        state.Press(10, fromHandle: true);

        Assert.False(state.ReleasePress(20, onHandle: false));
        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void A_cancelled_press_never_becomes_a_click()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);

        state.Press(10, fromHandle: true);
        state.CancelPress();

        Assert.False(state.ReleasePress(20, onHandle: true));
        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void Leaving_the_handle_before_the_delay_cancels_the_reveal()
    {
        var state = new RailSideState { RevealDelayMs = 3_000 };
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);

        state.EnterHandle(100);
        state.LeaveHandle();
        state.Advance(10_000);

        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void A_handle_under_a_stationary_pointer_needs_a_leave_and_a_new_entry()
    {
        var state = new RailSideState { RevealDelayMs = 3_000 };
        state.Start(0, obscured: false, docked: false);
        state.EnterHandle(100);
        state.Hide(200);

        // The pointer never moved, so the entry that follows a Hide is not a hover.
        state.EnterHandle(300);
        state.Advance(10_000);

        Assert.Equal(RailVisibility.Handle, state.Visibility);

        state.LeaveHandle();
        state.EnterHandle(11_000);
        state.Advance(14_000);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
    }

    [Fact]
    public void Suppression_cancels_a_pending_reveal_and_returns_the_handle()
    {
        var state = new RailSideState { RevealDelayMs = 3_000 };
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);
        state.EnterHandle(100);

        Assert.True(state.Suppress(200));

        Assert.Equal(RailVisibility.Obscured, state.Visibility);
        Assert.Null(state.RevealDeadline);

        state.Resume(300);

        Assert.Equal(RailVisibility.Handle, state.Visibility);

        state.Advance(10_000);

        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void A_handle_returned_under_a_stationary_pointer_needs_a_new_entry_after_suppression()
    {
        var state = new RailSideState { RevealDelayMs = 3_000 };
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);
        state.EnterHandle(100);

        state.Suppress(200);
        state.Resume(300);
        state.EnterHandle(400);
        state.Advance(10_000);

        Assert.Equal(RailVisibility.Handle, state.Visibility);

        state.LeaveHandle();
        state.EnterHandle(11_000);
        state.Advance(14_000);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
    }

    [Fact]
    public void A_press_dragged_past_six_dips_is_never_a_click_even_when_released_back_on_the_handle()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);

        state.Press(10, fromHandle: true);

        Assert.False(state.MovePress(5.9));
        Assert.True(state.MovePress(6));
        Assert.True(state.Dragging);

        Assert.False(state.ReleasePress(20, onHandle: true));
        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void Sideways_motion_alone_never_repositions_or_flips_a_rail()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);
        state.Hide(0);
        state.Press(10, fromHandle: true);

        // Horizontal travel is not reported to the state at all; the vertical figure stays
        // under the threshold, so the press is still a click.
        Assert.False(state.MovePress(0));
        Assert.True(state.ReleasePress(20, onHandle: true));
    }

    [Fact]
    public void Releasing_off_the_strip_with_auto_hide_off_leaves_the_rail_where_it_is()
    {
        var state = new RailSideState { AutoHideEnabled = false };
        state.Start(0, obscured: false, docked: false);

        state.EnterStrip(100);
        state.LeaveStrip(200);
        state.Advance(60_000);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
    }

    [Fact]
    public void Auto_hide_waits_the_configured_delay_after_the_pointer_leaves()
    {
        var state = new RailSideState { AutoHideEnabled = true, AutoHideDelayMs = 4_000 };
        state.Start(0, obscured: false, docked: false);

        state.EnterStrip(100);
        state.LeaveStrip(1_000);

        state.Advance(4_999);

        Assert.Equal(RailVisibility.Visible, state.Visibility);

        state.Advance(5_000);

        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void Re_entering_the_strip_cancels_the_auto_hide_wait()
    {
        var state = new RailSideState { AutoHideEnabled = true, AutoHideDelayMs = 4_000 };
        state.Start(0, obscured: false, docked: false);

        state.EnterStrip(100);
        state.LeaveStrip(1_000);
        state.EnterStrip(2_000);
        state.LeaveStrip(5_000);

        state.Advance(8_999);

        Assert.Equal(RailVisibility.Visible, state.Visibility);

        state.Advance(9_000);

        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void A_card_gets_its_grace_before_the_strip_waits_to_hide()
    {
        var state = new RailSideState
        {
            AutoHideEnabled = true,
            AutoHideDelayMs = 4_000,
            CardCloseDelayMs = 400,
            GaugeDwellMs = 180,
        };

        state.Start(0, obscured: false, docked: false);
        state.EnterGauge(100, RailItem.Cpu);
        state.Advance(280);

        Assert.Equal(RailPanel.HoverCard, state.Panel);

        // Leaving the row arms the card's grace, not the strip's wait.
        state.LeaveStrip(300);
        Assert.Null(state.AutoHideDeadline);

        state.Advance(700);

        Assert.Equal(RailPanel.None, state.Panel);
        Assert.Equal(4_700, state.AutoHideDeadline);

        state.Advance(4_699);
        Assert.Equal(RailVisibility.Visible, state.Visibility);

        state.Advance(4_700);
        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void A_pointer_that_crosses_into_the_open_card_keeps_it()
    {
        var state = new RailSideState { CardCloseDelayMs = 400, GaugeDwellMs = 180 };
        state.Start(0, obscured: false, docked: false);
        state.EnterGauge(100, RailItem.Disk);
        state.Advance(280);
        state.LeaveGauge(300);

        state.EnterCard(350);
        state.Advance(2_000);

        Assert.Equal(RailPanel.HoverCard, state.Panel);
        Assert.Equal(RailItem.Disk, state.PanelItem);
    }

    [Fact]
    public void A_card_closes_when_the_grace_runs_out_without_the_pointer()
    {
        var state = new RailSideState { CardCloseDelayMs = 400, GaugeDwellMs = 180 };
        state.Start(0, obscured: false, docked: false);
        state.EnterGauge(100, RailItem.Gpu);
        state.Advance(280);

        state.LeaveGauge(300);
        state.Advance(700);

        Assert.Equal(RailPanel.None, state.Panel);
        Assert.Null(state.PanelItem);
        Assert.True(state.NeedsFreshDwell);
    }

    [Fact]
    public void Entering_a_second_gauge_after_leaving_the_first_arms_a_new_dwell()
    {
        var state = new RailSideState { GaugeDwellMs = 180 };
        state.Start(0, obscured: false, docked: false);

        state.EnterGauge(100, RailItem.Cpu);
        state.LeaveGauge(120);
        state.EnterGauge(150, RailItem.Memory);

        state.Advance(329);

        Assert.Equal(RailPanel.None, state.Panel);

        state.Advance(330);

        Assert.Equal(RailItem.Memory, state.PanelItem);
    }

    [Fact]
    public void Scrolling_closes_the_card_and_suppresses_a_new_one_until_the_strip_settles()
    {
        var state = new RailSideState { CardCloseDelayMs = 400, GaugeDwellMs = 180 };
        state.Start(0, obscured: false, docked: false);
        state.EnterGauge(100, RailItem.Cpu);
        state.Advance(280);

        state.ScrollStarted(300);

        Assert.Equal(RailPanel.None, state.Panel);

        state.EnterGauge(350, RailItem.Gpu);
        state.Advance(2_000);

        Assert.Equal(RailPanel.None, state.Panel);

        state.ScrollSettled();
        state.LeaveGauge(3_000);
        state.EnterGauge(3_100, RailItem.Gpu);
        state.Advance(3_280);

        Assert.Equal(RailPanel.HoverCard, state.Panel);
    }

    [Fact]
    public void The_tab_toggles_the_actions_bubble()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);

        Assert.True(state.ToggleActions(100));
        Assert.Equal(RailPanel.Actions, state.Panel);

        Assert.False(state.ToggleActions(200));
        Assert.Equal(RailPanel.None, state.Panel);
    }

    [Fact]
    public void Actions_stays_open_while_the_pointer_is_over_the_bubble()
    {
        var state = new RailSideState { ActionsCloseDelayMs = 650 };
        state.Start(0, obscured: false, docked: false);
        state.ToggleActions(100);

        state.EnterActions(150);
        state.Advance(10_000);

        Assert.Equal(RailPanel.Actions, state.Panel);

        state.LeaveActions(10_100);
        state.Advance(10_750);

        Assert.Equal(RailPanel.None, state.Panel);
    }

    [Fact]
    public void Details_stays_until_it_is_closed_and_blocks_new_cards()
    {
        var state = new RailSideState { GaugeDwellMs = 180 };
        state.Start(0, obscured: false, docked: false);

        Assert.True(state.OpenDetails(100, RailItem.Cpu));
        Assert.Equal(RailPanel.Details, state.Panel);

        state.EnterStrip(200);
        state.EnterGauge(210, RailItem.Disk);
        state.Advance(2_000);

        Assert.Equal(RailPanel.Details, state.Panel);

        state.CloseDetails(2_100);

        Assert.Equal(RailPanel.None, state.Panel);
        Assert.True(state.NeedsFreshDwell);
    }

    [Fact]
    public void Details_stays_open_when_the_pointer_leaves_and_resumes_auto_hide_from_close()
    {
        var state = new RailSideState
        {
            AutoHideEnabled = true,
            AutoHideDelayMs = 4_000,
            GaugeDwellMs = 180,
        };
        state.Start(0, obscured: false, docked: false);
        state.EnterGauge(100, RailItem.Cpu);
        state.Advance(280);
        Assert.True(state.OpenDetails(300, RailItem.Cpu));

        state.EnterStrip(400);
        state.LeaveStrip(500);
        state.EnterGauge(600, RailItem.Disk);
        state.LeaveGauge(700);
        state.LeaveStrip(800);
        state.Advance(20_000);

        Assert.Equal(RailPanel.Details, state.Panel);
        Assert.Equal(RailItem.Cpu, state.PanelItem);

        state.CloseDetails(21_000);

        Assert.Equal(RailPanel.None, state.Panel);
        Assert.True(state.NeedsFreshDwell);
        Assert.Equal(25_000, state.AutoHideDeadline);

        state.Advance(24_999);
        Assert.Equal(RailVisibility.Visible, state.Visibility);

        state.Advance(25_000);
        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void A_docked_rail_can_open_and_close_details_but_never_retreats()
    {
        var state = new RailSideState { AutoHideEnabled = true, AutoHideDelayMs = 0 };
        state.Start(0, obscured: false, docked: true);

        Assert.True(state.OpenDetails(100, RailItem.Gpu));
        Assert.Equal(RailPanel.Details, state.Panel);
        Assert.Equal(RailItem.Gpu, state.PanelItem);

        state.CloseDetails(200);
        state.Advance(10_000);

        Assert.Equal(RailPanel.None, state.Panel);
        Assert.Equal(RailVisibility.Visible, state.Visibility);
        Assert.False(state.Hide(10_100));
    }

    [Fact]
    public void A_reserved_rail_shows_its_strip_and_never_retreats()
    {
        var state = new RailSideState { AutoHideEnabled = true, AutoHideDelayMs = 0 };
        state.Start(0, obscured: false, docked: true);

        state.EnterStrip(100);
        state.LeaveStrip(200);
        state.Advance(10_000);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
        Assert.False(state.Hide(10_100));
        Assert.False(state.HidesWithButton);
    }

    [Fact]
    public void Leaving_a_reservation_returns_a_visible_floating_rail_that_is_checked_again()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: true);
        state.Hide(100);

        state.SetDocked(false, 200);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
        Assert.True(state.WantsSample);
    }

    [Fact]
    public void A_running_cleanup_holds_the_auto_hide_until_it_finishes()
    {
        var state = new RailSideState { AutoHideEnabled = true, AutoHideDelayMs = 1_000 };
        state.Start(0, obscured: false, docked: false);
        state.SetCleaning(true, 100);

        state.EnterStrip(200);
        state.LeaveStrip(300);
        state.Advance(10_000);

        Assert.Equal(RailVisibility.Visible, state.Visibility);

        state.SetCleaning(false, 10_100);
        state.Advance(11_099);

        Assert.Equal(RailVisibility.Visible, state.Visibility);

        state.Advance(11_100);

        Assert.Equal(RailVisibility.Handle, state.Visibility);
    }

    [Fact]
    public void Suppression_discards_an_open_panel_and_a_drag()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);
        state.OpenDetails(100, RailItem.Gpu);

        state.Suppress(200);

        Assert.Equal(RailVisibility.Obscured, state.Visibility);
        Assert.Equal(RailPanel.None, state.Panel);
        Assert.False(state.Dragging);

        state.Resume(300);

        Assert.Equal(RailVisibility.Visible, state.Visibility);
        Assert.Equal(RailPanel.None, state.Panel);
    }

    [Fact]
    public void Change_and_sample_flags_are_taken_once()
    {
        var state = new RailSideState();
        state.Start(0, obscured: false, docked: false);
        _ = state.TakeChanged();

        state.Hide(10);

        Assert.True(state.TakeChanged());
        Assert.False(state.TakeChanged());

        state.Reveal(20);

        Assert.True(state.TakeSample());
        Assert.False(state.TakeSample());
    }
}

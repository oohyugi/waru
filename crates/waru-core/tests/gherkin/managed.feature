# language: en
# Managed by waru. The @id-… tag links each Scenario to its Run results; do not remove it.
Feature: Explore
  Users can open Explore Deals
  - Given a line that reads as a keyword

  # Popups that may appear at any time; the runner closes them whenever they show.
  Background:
    Given whenever text "Sign in" appears, the user taps "Close"

  @id-aaaa1111 @android @smoke
  Scenario: Open explore
    Given the user opens the app "Sample App"
    When the user taps text "Explore"
    # Review: this element has no text or accessibility label; the position is relative to the screen.
    And the user taps position "46%, 88%"
    Then text "Explore Deals" is visible

  @id-bbbb2222
  Scenario: Planned
    # Draft: no steps yet. Record or write its steps in waru.

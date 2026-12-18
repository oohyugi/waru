@web @team-checkout
Feature: Checkout
  Paying for a cart.

  Second paragraph of the description.

  Background: popups
    The rules below close popups.
    Given whenever text "Rate us" appears, the user presses the back button

  @id-eeee5555
  Scenario: Empty cart
    Given the user opens the app "Shop"
    Then text "Your cart is empty" is visible

  # Limits on how much one order may hold
  @limits
  Rule: At most three items
    Orders hold at most three items.

    Background:
      Given the user opens the app "Shop"

    @id-ffff6666
    Example: Fourth item
      When the user taps text "Add"
      Then text "At most 3 items" is visible

    @id-gggg7777
    Scenario: Third item
      When the user taps text "Add"

  Rule: Paying
    @id-hhhh8888
    Scenario: Pay by card
      When the user taps text "Pay"

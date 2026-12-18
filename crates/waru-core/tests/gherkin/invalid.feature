text before the feature
Feature: Messy
  A description.

  @id-jjjj0000
  Scenario: Missing keywords
    Given the user opens the app "Sample App"
    the user taps text "Explore"
    | a stray row |
    When the user presses the back button
      | a | b |
      | 1 |

  Background:
    When this background comes too late

  @id-kkkk1111
  Scenario: Open doc string
    Given the user types "x"
      """
      never closed

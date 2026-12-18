Feature: Notes

  @id-dddd4444
  Example: Write a long note
    Given the user opens the app "Notes"
    When the user enters into text "Body":
      """markdown
      # Title
        indented line

      a \"\"\" fence
      """
    And the user fills in:
      # field, value
      | field   | value          |
      | Title   | Shopping       |
      | Tags    | home\nweekly   |
      | Escaped | back\\slash    |
    * the user types:
      ```
      code
      ```
    Then these are visible:
      | text     |
      | Shopping |

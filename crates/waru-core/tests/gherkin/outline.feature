Feature: Login

  @id-cccc3333 @smoke
  Scenario Outline: Log in as <role>
    Sign in with each kind of account.

    Given the user opens the app "Sample App"
    When the user enters "<email>" into text "Email"
    And the user enters "<INPUT_1>" into text "Password"
    And the user taps text "Sign in"
    Then text "<greeting>" is visible

    @fast
    Examples: staff
      | role  | email          | greeting    |
      | admin | admin@test.dev | Hello admin |
      # a contractor account
      | guest | guest@test.dev | Hello, a\|b |

    Scenarios: nobody
      Accounts that are not set up.

      | role | email | greeting |
